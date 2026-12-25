// The AI chat: calls to the server and the conversation, kept while the page
// is open (also when the editor is not shown).

import { ApiError } from './api';
import type { Pipeline } from './pipeline';

export type Provider = 'anthropic' | 'openai';
export const PROVIDERS: Provider[] = ['anthropic', 'openai'];
export const PROVIDER_NAME: Record<Provider, string> = { anthropic: 'Claude (Anthropic)', openai: 'OpenAI' };
/** Chosen when the list has it and the user has not picked one. */
const PREFERRED: Record<Provider, string> = { anthropic: 'claude-opus-5-6', openai: 'gpt-6.3-astra' };

export interface AiStatus {
  enabled: boolean;
  keychain: boolean;
  providers: { id: Provider; source: 'keychain' | 'memory' | 'env' | null }[];
}

export interface Model {
  id: string;
  name: string;
}

export interface Proposal {
  pipeline: Pipeline;
  before: string;
  after: string;
  problem: string | null;
  review: boolean;
}

export type Entry =
  | { role: 'user'; text: string }
  | { role: 'assistant'; text: string; tools: string[] }
  | { role: 'error'; code: string; text: string }
  | { role: 'proposal'; proposal: Proposal; base: string; applied: boolean };

async function json<T>(url: string, init?: RequestInit): Promise<T> {
  let res: Response;
  try {
    res = await fetch(url, init);
  } catch {
    throw new ApiError('offline', true);
  }
  const body = await res.json().catch(() => null);
  if (!res.ok) throw new ApiError(body?.error ?? `HTTP ${res.status}`, false, body?.code);
  return body as T;
}

export const aiStatus = () => json<AiStatus>('/api/ai/status');

export const setKey = (provider: Provider, key: string) =>
  json<AiStatus>('/api/ai/key', {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ provider, key }),
  });

export const listModels = async (provider: Provider) =>
  (await json<{ models: Model[] }>(`/api/ai/models?provider=${provider}`)).models;

type Event =
  | { type: 'text'; text: string }
  | { type: 'tool'; name: string }
  | { type: 'proposal'; proposal: Proposal }
  | { type: 'done'; history: unknown[] }
  | { type: 'error'; code: string; message: string };

async function* events(res: Response): AsyncGenerator<Event> {
  const reader = res.body!.getReader();
  const decoder = new TextDecoder();
  let rest = '';
  for (;;) {
    const { done, value } = await reader.read();
    rest += decoder.decode(value, { stream: !done });
    const lines = rest.split('\n');
    rest = lines.pop() ?? '';
    for (const line of lines) if (line) yield JSON.parse(line) as Event;
    if (done) return;
  }
}

/** The text of the conversation, for a service that did not take part. */
export function asText(entries: Entry[]): unknown[] {
  const out: unknown[] = [];
  let question: string | null = null;
  for (const e of entries) {
    if (e.role === 'user') question = e.text;
    else if (e.role === 'assistant' && question !== null && e.text) {
      out.push({ role: 'user', content: question }, { role: 'assistant', content: e.text });
      question = null;
    }
  }
  return out;
}

const PREFS = 'hoppin.ai';

function prefs(): { provider?: Provider; models?: Partial<Record<Provider, string>> } {
  try {
    return JSON.parse(localStorage.getItem(PREFS) ?? '{}');
  } catch {
    return {};
  }
}

class Chat {
  status = $state<AiStatus | null>(null);
  provider = $state<Provider>(prefs().provider ?? 'anthropic');
  chosen = $state<Partial<Record<Provider, string>>>(prefs().models ?? {});
  models = $state<Partial<Record<Provider, Model[]>>>({});
  modelsError = $state('');
  entries = $state<Entry[]>([]);
  busy = $state(false);
  #history: unknown[] = [];
  #historyOf: Provider | null = null;
  /** The definition the history already holds. */
  #sent = '';
  #abort: AbortController | null = null;

  get model(): string {
    return this.chosen[this.provider] ?? '';
  }

  #save() {
    try {
      localStorage.setItem(PREFS, JSON.stringify({ provider: this.provider, models: this.chosen }));
    } catch {
      // Private mode: the choice lasts for this page only.
    }
  }

  hasKey(provider: Provider): boolean {
    return !!this.status?.providers.find((p) => p.id === provider)?.source;
  }

  async load() {
    this.status = await aiStatus();
    // Start on a service there is a key for.
    if (!this.hasKey(this.provider)) {
      const other = PROVIDERS.find((p) => this.hasKey(p));
      if (other) this.provider = other;
    }
    await this.loadModels();
  }

  async loadModels() {
    const provider = this.provider;
    this.modelsError = '';
    if (!this.hasKey(provider) || this.models[provider]) return;
    try {
      const list = await listModels(provider);
      this.models = { ...this.models, [provider]: list };
      if (!list.some((m) => m.id === this.chosen[provider])) {
        const id = list.find((m) => m.id === PREFERRED[provider])?.id ?? list[0]?.id;
        this.chosen = { ...this.chosen, [provider]: id };
      }
    } catch (e) {
      this.modelsError = String((e as Error).message);
    }
  }

  /** A key changed: the lists may differ now. */
  forgetModels(status: AiStatus) {
    this.status = status;
    this.models = {};
  }

  pick(provider: Provider) {
    this.provider = provider;
    this.#save();
    void this.loadModels();
  }

  pickModel(id: string) {
    this.chosen = { ...this.chosen, [this.provider]: id };
    this.#save();
  }

  clear() {
    this.stop();
    this.entries = [];
    this.#history = [];
    this.#historyOf = null;
    this.#sent = '';
  }

  stop() {
    this.#abort?.abort();
  }

  async send(message: string, pipeline: Pipeline, selected: string | null, lang: string) {
    if (this.busy || !message.trim() || !this.model) return;
    const provider = this.provider;
    const same = this.#historyOf === provider;
    const history = same ? this.#history : asText(this.entries);
    const definition = JSON.stringify({ ...pipeline, layout: {} });
    this.entries.push({ role: 'user', text: message });
    this.entries.push({ role: 'assistant', text: '', tools: [] });
    const reply = this.entries[this.entries.length - 1] as Extract<Entry, { role: 'assistant' }>;
    const fail = (code: string, text: string) => this.entries.push({ role: 'error', code, text });
    this.busy = true;
    this.#abort = new AbortController();
    try {
      const res = await fetch('/api/ai/chat', {
        method: 'POST',
        headers: { 'content-type': 'application/json' },
        signal: this.#abort.signal,
        body: JSON.stringify({
          provider,
          model: this.model,
          lang,
          pipeline,
          selected,
          message,
          history,
          include_definition: !same || definition !== this.#sent,
        }),
      });
      if (!res.ok) {
        const body = await res.json().catch(() => null);
        fail(body?.code ?? 'ai_api', body?.error ?? `HTTP ${res.status}`);
        return;
      }
      let finished = false;
      for await (const e of events(res)) {
        if (e.type === 'text') reply.text += e.text;
        else if (e.type === 'tool') reply.tools.push(e.name);
        else if (e.type === 'proposal') {
          this.entries.push({ role: 'proposal', proposal: e.proposal, base: definition, applied: false });
        } else if (e.type === 'error') {
          finished = true;
          fail(e.code, e.message);
        } else {
          finished = true;
          this.#history = e.history;
          this.#historyOf = provider;
          this.#sent = definition;
        }
      }
      if (!finished) fail('ai_network', '');
    } catch (e) {
      if (this.#abort?.signal.aborted) fail('ai_cancelled', '');
      else fail('ai_network', String((e as Error).message));
    } finally {
      this.busy = false;
    }
  }
}

export const chat = new Chat();
