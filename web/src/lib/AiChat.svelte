<script lang="ts">
  import { onMount, tick } from 'svelte';
  import { MessageSquarePlus, Send, Settings, Square, TriangleAlert, X } from '@lucide/svelte';
  import { i18n } from './i18n.svelte';
  import { chat, PROVIDERS, PROVIDER_NAME, type Entry, type Provider } from './ai.svelte';
  import { definitionDiff, type DiffLine } from './definitionDiff';
  import type { Pipeline } from './pipeline';

  let {
    pipeline,
    selected,
    onapply,
    onclose,
  }: {
    pipeline: () => Pipeline;
    selected: string | null;
    onapply: (next: Pipeline) => void;
    onclose: () => void;
  } = $props();

  const t = i18n.t;
  let draft = $state('');
  let log: HTMLDivElement;
  let loadError = $state('');

  onMount(() => {
    chat.load().catch((e) => (loadError = String((e as Error).message)));
  });

  const ready = $derived(chat.hasKey(chat.provider) && !!chat.model);

  async function send() {
    if (!ready || chat.busy || !draft.trim()) return;
    const message = draft.trim();
    draft = '';
    const done = chat.send(message, pipeline(), selected, i18n.locale);
    await scroll();
    await done;
    await scroll();
  }

  async function scroll() {
    await tick();
    log?.scrollTo({ top: log.scrollHeight });
  }

  // Follow the answer while it arrives.
  $effect(() => {
    const last = chat.entries.at(-1);
    if (last?.role === 'assistant') void last.text;
    if (log && log.scrollHeight - log.scrollTop - log.clientHeight < 120) void scroll();
  });

  /** Changed lines with two lines of context. */
  function shown(before: string, after: string): (DiffLine | null)[] {
    const all = definitionDiff(before, after);
    if (!all) return after.split('\n').map((text) => ({ kind: 'same', text }));
    const near = all.map((_, i) => all.slice(Math.max(0, i - 2), i + 3).some((l) => l.kind !== 'same'));
    const out: (DiffLine | null)[] = [];
    all.forEach((l, i) => {
      if (near[i]) out.push(l);
      else if (out.at(-1) !== null) out.push(null);
    });
    return out;
  }

  function changed(e: Extract<Entry, { role: 'proposal' }>): boolean {
    return JSON.stringify({ ...pipeline(), layout: {} }) !== e.base;
  }

  function apply(e: Extract<Entry, { role: 'proposal' }>) {
    if (changed(e)) return;
    onapply(e.proposal.pipeline);
    e.applied = true;
  }

  function errorText(code: string, text: string): string {
    const key = `ai.err.${code}`;
    const known = i18n.has(key) ? t(key) : '';
    return [known, text].filter(Boolean).join(' ');
  }
</script>

<aside class="ai" aria-label={t('ai.title')}>
  <header>
    <h2>{t('ai.title')}</h2>
    <span class="spacer"></span>
    <button class="icon" title={t('ai.new')} aria-label={t('ai.new')} onclick={() => chat.clear()} disabled={!chat.entries.length}>
      <MessageSquarePlus size={16} strokeWidth={1.5} />
    </button>
    <a class="icon" href="#/settings" title={t('ai.settings')} aria-label={t('ai.settings')}>
      <Settings size={16} strokeWidth={1.5} />
    </a>
    <button class="icon" title={t('pe.close')} aria-label={t('pe.close')} onclick={onclose}>
      <X size={16} strokeWidth={1.5} />
    </button>
  </header>

  <div class="pickers">
    <select class="select" aria-label={t('ai.provider')} value={chat.provider} disabled={chat.busy}
      onchange={(e) => chat.pick(e.currentTarget.value as Provider)}>
      {#each PROVIDERS as p (p)}<option value={p}>{PROVIDER_NAME[p]}</option>{/each}
    </select>
    <select class="select" aria-label={t('ai.model')} value={chat.model} disabled={chat.busy || !chat.models[chat.provider]}
      onchange={(e) => chat.pickModel(e.currentTarget.value)}>
      {#each chat.models[chat.provider] ?? [] as m (m.id)}<option value={m.id}>{m.name}</option>{/each}
    </select>
  </div>

  <div class="log" bind:this={log} aria-live="polite">
    {#if loadError}
      <p class="error"><TriangleAlert size={14} strokeWidth={1.5} />{loadError}</p>
    {:else if chat.status && !chat.status.enabled}
      <p class="note">{t('ai.off')}</p>
    {:else if chat.status && !chat.hasKey(chat.provider)}
      <p class="note">{t('ai.noKey', { provider: PROVIDER_NAME[chat.provider] })}
        <a href="#/settings">{t('ai.openSettings')}</a></p>
    {:else if chat.modelsError}
      <p class="error"><TriangleAlert size={14} strokeWidth={1.5} />{chat.modelsError}</p>
    {:else if !chat.entries.length}
      <p class="note">{t('ai.intro')}</p>
      <p class="note small">{t('ai.sends')}</p>
    {/if}

    {#each chat.entries as e, i (i)}
      {#if e.role === 'user'}
        <p class="msg user">{e.text}</p>
      {:else if e.role === 'assistant'}
        {#if e.tools.length}<p class="note small">{t('ai.worked', { n: e.tools.length })}</p>{/if}
        {#if e.text}<p class="msg">{e.text}</p>{/if}
        {#if chat.busy && i === chat.entries.length - 1}<p class="note small">{t('ai.thinking')}</p>{/if}
      {:else if e.role === 'error'}
        <p class="error" role="alert"><TriangleAlert size={14} strokeWidth={1.5} />{errorText(e.code, e.text)}</p>
      {:else}
        <section class="proposal" aria-label={t('ai.proposal')}>
          <h3>{t('ai.proposal')}</h3>
          {#if e.proposal.review}<p class="warn">{t('ai.review')}</p>{/if}
          {#if e.proposal.problem}<p class="warn">{e.proposal.problem}</p>{/if}
          <pre>{#each shown(e.proposal.before, e.proposal.after) as line, n (n)}{#if line}<span class={line.kind}>{line.kind === 'added' ? '+' : line.kind === 'removed' ? '-' : ' '} {line.text}
</span>{:else}<span class="gap">…
</span>{/if}{/each}</pre>
          {#if e.applied}
            <p class="note small">{t('ai.applied')}</p>
          {:else if changed(e)}
            <p class="note small">{t('ai.stale')}</p>
          {:else}
            <button class="btn primary sm" onclick={() => apply(e)} disabled={chat.busy}>{t('ai.apply')}</button>
          {/if}
        </section>
      {/if}
    {/each}
  </div>

  <form onsubmit={(e) => { e.preventDefault(); void send(); }}>
    <textarea class="input" rows="3" bind:value={draft} placeholder={t('ai.placeholder')} aria-label={t('ai.message')}
      disabled={!ready}
      onkeydown={(e) => {
        // Enter sends; not while an input method is composing CJK text.
        if (e.key === 'Enter' && !e.shiftKey && !e.isComposing && e.keyCode !== 229) {
          e.preventDefault();
          void send();
        }
      }}></textarea>
    {#if chat.busy}
      <button type="button" class="btn" onclick={() => chat.stop()}><Square size={16} strokeWidth={1.5} />{t('ai.stop')}</button>
    {:else}
      <button type="submit" class="btn primary" disabled={!ready || !draft.trim()}><Send size={16} strokeWidth={1.5} />{t('ai.send')}</button>
    {/if}
  </form>
</aside>

<style>
  .ai {
    position: fixed;
    top: 0;
    right: 0;
    bottom: 0;
    z-index: 30;
    width: min(440px, 100vw);
    display: flex;
    flex-direction: column;
    background: var(--card);
    border-left: 1px solid var(--line);
    box-shadow: -8px 0 24px rgb(0 0 0 / 0.08);
  }
  header {
    display: flex;
    align-items: center;
    gap: 4px;
    padding: 12px 16px 8px;
  }
  h2 {
    margin: 0;
    font-size: 15px;
  }
  .spacer {
    flex: 1;
  }
  header .icon {
    display: inline-flex;
    padding: 6px;
    border: 0;
    border-radius: var(--radius);
    background: none;
    color: var(--text-2);
    cursor: pointer;
  }
  header .icon:hover {
    background: var(--raised);
  }
  header .icon:disabled {
    opacity: 0.4;
    cursor: default;
  }
  .pickers {
    display: grid;
    grid-template-columns: 190px minmax(0, 1fr);
    gap: 8px;
    padding: 0 16px 12px;
    border-bottom: 1px solid var(--line);
  }
  .log {
    flex: 1;
    min-height: 0;
    overflow: auto;
    padding: 12px 16px;
    display: flex;
    flex-direction: column;
    gap: 10px;
  }
  .msg {
    margin: 0;
    white-space: pre-wrap;
    overflow-wrap: anywhere;
    line-height: 1.6;
  }
  .msg.user {
    align-self: flex-end;
    max-width: 90%;
    background: var(--raised);
    border-radius: var(--radius);
    padding: 8px 12px;
  }
  .note {
    margin: 0;
    color: var(--muted);
    line-height: 1.6;
  }
  .small {
    font-size: 12px;
  }
  .error,
  .warn {
    margin: 0;
    display: flex;
    gap: 6px;
    align-items: flex-start;
    color: var(--danger, #b91c1c);
    overflow-wrap: anywhere;
  }
  .warn {
    font-size: 13px;
    color: var(--text-2);
    border-left: 3px solid var(--accent);
    padding-left: 8px;
  }
  .proposal {
    border: 1px solid var(--line);
    border-radius: var(--radius);
    padding: 10px;
    display: flex;
    flex-direction: column;
    gap: 8px;
  }
  .proposal h3 {
    margin: 0;
    font-size: 13px;
  }
  .proposal .btn {
    align-self: flex-start;
  }
  pre {
    margin: 0;
    max-height: 260px;
    overflow: auto;
    font-size: 12px;
    background: var(--raised);
    border-radius: 6px;
    padding: 8px;
  }
  pre span {
    display: block;
    white-space: pre;
  }
  pre .added {
    background: rgb(22 163 74 / 0.16);
  }
  pre .removed {
    background: rgb(220 38 38 / 0.16);
  }
  pre .gap {
    color: var(--muted);
  }
  form {
    border-top: 1px solid var(--line);
    padding: 12px 16px;
    display: flex;
    flex-direction: column;
    gap: 8px;
  }
  form textarea {
    resize: vertical;
    height: auto;
    padding: 8px 10px;
  }
  form .btn {
    align-self: flex-end;
  }
</style>
