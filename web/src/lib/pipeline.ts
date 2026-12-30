// The pipeline editor's model and API (`/api/pipeline/*`).

import { ApiError, waits, postJson } from './api';

export type Role = 'input' | 'transform' | 'output' | 'action';
/** Pipelines: rows, true, false, error. Workflows: success, failure, always. */
export type When = 'rows' | 'true' | 'false' | 'error' | 'success' | 'failure' | 'always';
export type Kind = 'pipeline' | 'workflow';

export interface StepType {
  type: string;
  kind: Kind;
  role: Role;
  keys: string[];
}

export interface Field {
  key: string;
  /** Inline TOML: `"a.csv"`, `true`, `["a", "b"]`. */
  value: string;
}

export interface Step {
  name: string;
  type: string;
  fields: Field[];
}

export interface Hop {
  from: string;
  to: string;
  when: When;
}

/** An annotation; the imported Hop snapshot keeps settings we do not render. */
export interface CanvasNote {
  text: string;
  x?: number | null;
  y?: number | null;
  width?: number | null;
  height?: number | null;
  hop_source?: string | null;
}

export interface SettingNote {
  step: string;
  key: string;
  text: string;
}

/** Original XML comment; position describes the source, not the TOML. */
export interface SourceComment {
  parent: string;
  before_child: number;
  text_offset: number;
  text: string;
  generated_header?: boolean;
}

/** What the design check found (see `designCheck.ts`). */
export interface Finding {
  level: 'warning' | 'note';
  code: string;
  /** The step or action (a schedule: its name). */
  at: string;
  params: Record<string, string>;
  /** In English, for a code this version of the page does not know. */
  message: string;
  /** The `accept-findings` entry that approves it as it is now. */
  entry?: string;
  /** It was approved, but the content has changed since. */
  changed?: boolean;
}

export interface Pipeline {
  /** A workflow's steps are its actions. */
  kind?: Kind;
  name: string;
  description: string | null;
  tags?: string[];
  parameters: [string, string][];
  /** `税込(金額)` and its expression. */
  functions?: [string, string][];
  /** Files of functions shared with other pipelines. */
  function_files?: string[];
  steps: Step[];
  hops: Hop[];
  layout: Record<string, [number, number]>;
  canvas_notes?: CanvasNote[];
  setting_notes?: SettingNote[];
  source_comments?: SourceComment[];
  /** `fail-on-rejected` and `keep-failures`, kept as the file has them. */
  fail_on_rejected?: boolean;
  keep_failures?: boolean;
  /** `accept-findings`, kept as the file has them. */
  accept_findings?: string[];
}

export interface Problem {
  message: string;
  step: string | null;
  key: string | null;
  hop: number | null;
}

export interface Answer {
  pipeline: Pipeline | null;
  toml: string;
  problem: Problem | null;
  notes?: string[];
}

export const ROUTES: Record<Kind, When[]> = {
  pipeline: ['rows', 'true', 'false', 'error'],
  workflow: ['success', 'failure', 'always'],
};

export const kindOf = (p: Pipeline): Kind => p.kind ?? 'pipeline';

/** Text for matching: full-width letters, digits and half-width katakana
 * folded (NFKC), lower case, hiragana as katakana. */
export function fold(s: string): string {
  return s
    .normalize('NFKC')
    .toLowerCase()
    .replace(/[\u3041-\u3096]/g, (c) => String.fromCharCode(c.charCodeAt(0) + 0x60));
}

/** Whether every word of `query` is in one of `texts` (see {@link fold}). */
export function matchesAll(query: string, ...texts: string[]): boolean {
  const hay = fold(texts.join('\n'));
  return fold(query)
    .split(/\s+/)
    .filter(Boolean)
    .every((w) => hay.includes(w));
}

/** A URL to show: percent-encoded names (`%E5%A3%B2`) as their letters. */
export function shownUrl(url: string): string {
  try {
    return decodeURI(url);
  } catch {
    return url;
  }
}

export function emptyPipeline(kind: Kind = 'pipeline'): Pipeline {
  return { kind, name: '', description: null, parameters: [], steps: [], hops: [], layout: {} };
}

export async function call<T>(url: string, init: RequestInit): Promise<T> {
  let res: Response;
  try {
    res = await fetch(url, init);
  } catch {
    throw new ApiError('offline', true);
  }
  const body = await res.json().catch(() => null);
  if (!res.ok) throw new ApiError(body?.error ?? `HTTP ${res.status}`, false, body?.code, body?.params ?? {});
  waits(res.status, body);
  return body as T;
}

export const stepTypes = () => call<StepType[]>('/api/pipeline/steps', {});
export const parseToml = (text: string) => call<Answer>('/api/pipeline/parse', { method: 'POST', body: text });
export const compose = (p: Pipeline) =>
  call<Answer>('/api/pipeline/compose', {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify(p),
  });
export interface ColumnLineageKey { step: string; column: string }
export interface ColumnLineageNode extends ColumnLineageKey {
  status: 'pass' | 'computed' | 'source' | 'unverified' | 'missing' | 'unknown' | 'lookup';
  dependencies: ColumnLineageKey[];
}
export interface ColumnLineageAnswer { nodes: ColumnLineageNode[]; error: string | null; truncated: boolean }
export const columnLineage = (pipeline: Pipeline, step: string, column: string) =>
  call<ColumnLineageAnswer>('/api/pipeline/column-lineage', {
    method: 'POST', headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ pipeline, step, column }),
  });

export const importHop = (f: File) =>
  call<Answer>(`/api/pipeline/import-hop?${new URLSearchParams({ name: f.name })}`, { method: 'POST', body: f });

export interface Count {
  step: string;
  processing_ns?: number;
  rows_in: number;
  rows_out: number;
  skipped: number;
  rejected: number;
  to_false: number;
  to_error: number;
}

export interface RouteRows {
  /** The next step; null where the step has none (or is an output). */
  to: string | null;
  when: When;
  columns: { name: string; type: string }[];
  rows: string[][];
  total: number;
}

export interface PreviewAnswer {
  step: string;
  problem: Problem | null;
  /** `writes`: a step before this one writes while it runs. */
  blocked: string | null;
  routes: RouteRows[];
  counts: Count[];
  base_dir: string;
  millis: number;
}

export interface ActionResult {
  name: string;
  ok: boolean;
  message: string;
  millis: number;
  depth: number;
}

export interface RunAnswer {
  references?: import("./referenceData").ReferenceUse[];
  /** Workflows: each action that ran. */
  actions?: ActionResult[];
  problem: Problem | null;
  counts: Count[];
  outputs: [string, string][];
  read: number;
  written: number;
  rejected: number;
  base_dir: string;
  millis: number;
  /** The rejected rows can be downloaded (`rejectedUrl`). */
  rejected_rows?: boolean;
  cancelled?: boolean;
  /** How the run ended for what it writes (runs before 0.6.2 have none). */
  state?: RunState;
  /** Pipelines: what became of each output. */
  output_states?: OutputStatus[];
  /** The outputs were written but the incremental checkpoint was not saved. */
  checkpoint_unsaved?: boolean;
}

export type RunState = 'ok' | 'rolled-back' | 'partial' | 'cancelled' | 'awaiting-review';

export interface OutputStatus {
  name: string;
  state: 'written' | 'rolled-back' | 'not-uploaded';
}

export const json = (body: unknown): RequestInit => ({
  method: 'POST',
  headers: { 'content-type': 'application/json' },
  body: JSON.stringify(body),
});

/** Values typed in the editor and never saved (passwords), as name/value pairs. */
export type Secrets = [string, string][];

export const previewStep = (pipeline: Pipeline, step: string, secrets: Secrets) =>
  call<PreviewAnswer>('/api/pipeline/preview', json({ pipeline, step, secrets }));

export interface CachedInputs {
  cache_id: number;
  inputs: { from: string; when: When; rows: number }[];
}
export const cacheInputs = (pipeline: Pipeline, step: string, secrets: Secrets) =>
  call<CachedInputs>('/api/pipeline/cache', json({ pipeline, step, secrets }));
export const previewCached = (pipeline: Pipeline, step: string, cache_id: number, secrets: Secrets, target = step) =>
  call<PreviewAnswer>('/api/pipeline/preview-cached', json({ pipeline, step, target, cache_id, secrets }));
export const clearCachedInputs = () => call<void>('/api/pipeline/cache', { method: 'DELETE' });
export interface DebugStatus {
  id: number;
  state: 'running' | 'paused' | 'finished' | 'failed' | 'cancelled';
  hits: number;
  row: { number: number; cells: { name: string; type: string; value: string | null }[] } | null;
  answer: PreviewAnswer | null;
  error: string | null;
}
export const startDebug = (pipeline: Pipeline, step: string, cache_id: number, condition: string, secrets: Secrets) =>
  call<{ id: number }>('/api/pipeline/debug', json({ pipeline, step, cache_id, condition, secrets }));
export const getDebug = (id: number) => call<DebugStatus>(`/api/pipeline/debug/${id}`, {});
export const resumeDebug = (id: number) => call<void>(`/api/pipeline/debug/${id}/resume`, { method: 'POST' });
export const cancelDebug = (id: number) => call<void>(`/api/pipeline/debug/${id}/cancel`, { method: 'POST' });

export interface RunStatus {
  id: number;
  done: boolean;
  millis: number;
  /** Counts so far, updated after every 1024 rows. */
  counts: Count[];
  answer: RunAnswer | null;
}

export const startRun = (pipeline: Pipeline, secrets: Secrets, profileSteps = false) =>
  call<{ id: number }>('/api/pipeline/run', json({ pipeline, secrets, profile_steps: profileSteps }));
export interface RunEntry {
  id: number;
  name: string;
  started_at: number;
  again_of: number | null;
  done: boolean;
  ok: boolean;
  millis: number;
  read: number;
  written: number;
  rejected: number;
  problem: Problem | null;
  steps: number;
  kind: Kind;
  /** Fingerprint of the definition that ran. */
  version: string;
  /** Name of the schedule that started it; null: started by hand. */
  trigger: string | null;
  /** The user who started it, where users sign in. */
  started_by?: string | null;
  state: RunState | null;
  output_states: OutputStatus[];
  /** A partly written run: the later run of it that finished. */
  recovered_by: number | null;
}

export interface RunList {
  runs: RunEntry[];
  /** Where past runs are kept; null: only until hoppin serve stops. */
  store: { path: string; keep_days: number } | null;
}

export const runHistory = () => call<RunList>('/api/pipeline/runs', {});
export const pipelineOfRun = (id: number) => call<Pipeline>(`/api/pipeline/runs/${id}`, {});
/** What running a past run again would add twice. */
export interface Repeats {
  repeats: { table: string; step: string | null }[];
  unsure: boolean;
}
export const repeatsOfRun = (id: number) => call<Repeats>(`/api/pipeline/runs/${id}/repeats`, {});
export const runAgain = (id: number, secrets: Secrets) =>
  call<{ id: number }>(`/api/pipeline/runs/${id}/again`, json({ secrets }));
/** A pipeline or workflow file in the folder hoppin serve was started in. */
export interface FoundFile {
  path: string;
  name: string;
  description: string;
  tags: string[];
  kind: Kind;
  format: 'hoppin' | 'hop';
  steps: string[];
  types: string[];
  modified: number;
  problem: string | null;
}

export const findFiles = (q: string) =>
  call<{ folder: string; files: FoundFile[]; more: boolean }>(`/api/pipeline/files?q=${encodeURIComponent(q)}`, {});
/** One folder under the folder hoppin serve was started in. */
export interface Listing {
  dir: string;
  entries: { name: string; path: string; dir: boolean; size: number }[];
  more: boolean;
}
export const browse = (dir: string) => call<Listing>(`/api/browse?dir=${encodeURIComponent(dir)}`, {});
export const openFile = (path: string) => call<Answer>(`/api/pipeline/file?path=${encodeURIComponent(path)}`, {});

/** A pipeline unit test (`*.test.toml`) in the folder hoppin serve was started in. */
export interface TestFile {
  path: string;
  name: string;
  pipeline: string;
  pipeline_path: string | null;
  problem: string | null;
}

export interface TestResult {
  path: string;
  name: string;
  ok: boolean;
  failures: string[];
  elapsed_ms: number;
}

export const listTests = () => call<{ folder: string; tests: TestFile[] }>('/api/tests', {});
export const runTest = (path: string, secrets: Secrets) => call<TestResult>('/api/tests/run', json({ path, secrets }));

/** Runs a failed workflow again from the action that failed. */
export const resumeRun = (id: number, secrets: Secrets) =>
  call<{ id: number }>(`/api/pipeline/runs/${id}/resume`, json({ secrets }));
export const runStatus = (id: number) => call<RunStatus>(`/api/pipeline/run/${id}`, {});
/** When a schedule runs; times are HH:MM on the server's clock. */
export type Timetable =
  | { every: 'minutes'; minutes: number }
  | ({ every: 'day' } & At)
  | ({ every: 'week'; days: number[] } & At)
  | ({ every: 'month'; months?: number[] } & MonthOn & At)
  | { every: 'cron'; expr: string };

/** One day of a month (31: its last), several, or the `week`th (-1: last)
 *  `weekday` (1 Monday … 7 Sunday). */
export type MonthOn =
  | { day: number; days?: undefined; week?: undefined; weekday?: undefined }
  | { days: number[]; day?: undefined; week?: undefined; weekday?: undefined }
  | { week: number; weekday: number; day?: undefined; days?: undefined };

/** The starts within a day: one time, several, or every `minutes` from `from`
 *  to `to` (a `to` before `from` is on the next day). */
export type At = { time: string } | { times: string[] } | { from: string; to: string; minutes: number };

export interface Schedule {
  id: number;
  name: string;
  enabled: boolean;
  when: Timetable;
  /** Milliseconds since 1970 of the next start; null when off. */
  next_at: number | null;
  last_run: number | null;
  pipeline: string;
  kind: Kind;
  /** Password parameters hoppin serve must get from environment variables. */
  needs_env: string[];
  /** Starts missed while hoppin serve was stopped: run once when back, or skip them. */
  catch_up: CatchUp;
  /** The starts it missed the last time hoppin serve was not running. */
  missed: Missed | null;
  /** Turns skipped since it was saved because the previous run was still going. */
  skipped: { count: number; last_at: number } | null;
  /** Runs must have finished by this time of day (HH:MM). */
  finish_by?: string;
  /** Runs must finish within this many minutes of starting. */
  max_minutes?: number;
  /** The last run that did not finish in time. */
  overdue: { run: number; due_at: number } | null;
  /** How the next or current run is expected to meet its limit, from past runs. */
  forecast: { takes: number; ends_at: number; late: boolean; slower: boolean } | null;
  /** Its last run was cut off by a stop of hoppin serve. */
  stopped: boolean;
  /** Problems with its timing. */
  findings: Finding[];
}

export type CatchUp = 'once' | 'skip';

export interface Missed {
  count: number;
  first_at: number;
  last_at: number;
  /** The run that caught up; null: skipped (or the previous run was still going). */
  run: number | null;
}

export interface ScheduleRequest {
  id?: number;
  name: string;
  enabled: boolean;
  when: Timetable;
  catch_up: CatchUp;
  finish_by?: string;
  max_minutes?: number;
  pipeline?: Pipeline;
}

export const schedules = () => call<Schedule[]>('/api/schedules', {});
export const saveSchedule = (r: ScheduleRequest) => call<Schedule>('/api/schedules', json(r));
export const deleteSchedule = (id: number) =>
  call<{ deleted: boolean }>(`/api/schedules/${id}`, { method: 'DELETE' });
/** The next starts of a timetable, in milliseconds since 1970. */
export const previewSchedule = (when: Timetable) => call<{ next: number[] }>('/api/schedules/preview', json({ when }));
export const pipelineOfSchedule = (id: number) => call<Pipeline>(`/api/schedules/${id}`, {});

export const cancelRun = (id: number) =>
  call<{ cancelled: boolean }>(`/api/pipeline/run/${id}/cancel`, { method: 'POST' });
/** The rows run `id` rejected, as CSV. */
export const rejectedUrl = (id: number) => `/api/pipeline/runs/${id}/rejected`;
/** Every kept run, to download as CSV (for a spreadsheet) or JSON. */
export const runsExportUrl = (format: 'csv' | 'json') => `/api/pipeline/runs/export?format=${format}`;

// --- Database connections ------------------------------------------------

export type DbKind = 'postgres' | 'mysql' | 'mariadb' | 'sqlite' | 'snowflake';
export const DB_KINDS: DbKind[] = ['postgres', 'mysql', 'mariadb', 'sqlite', 'snowflake'];
export const DB_LABEL: Record<DbKind, string> = {
  postgres: 'PostgreSQL',
  mysql: 'MySQL',
  mariadb: 'MariaDB',
  sqlite: 'SQLite',
  snowflake: 'Snowflake',
};
export const DB_PORT: Record<DbKind, string> = { postgres: '5432', mysql: '3306', mariadb: '3306', sqlite: '', snowflake: '' };

/** A connection is a parameter `NAME_URL` that holds a database URL. */
export interface Connection {
  name: string;
  kind: DbKind;
  host: string;
  port: string;
  database: string;
  user: string;
  /** For SQLite: the database file. */
  file: string;
  /** For Snowflake: the named connection (`HOPPIN_SNOWFLAKE_NAME_*`). */
  connection?: string;
}

/** A connection saved for other pipelines (no password). */
export interface SavedConnection {
  name: string;
  url: string;
  /** Its password is kept in the computer's credential store. */
  password_kept: boolean;
}

export interface ConnectionLibrary {
  connections: SavedConnection[];
  /** Passwords can be kept in the credential store. */
  keychain: boolean;
}

export const savedConnections = () => call<ConnectionLibrary>('/api/connections', {});
/** `password`: keep it; '' forgets the kept one; undefined: no change. */
export const keepConnection = (name: string, url: string, password?: string) =>
  call<SavedConnection>('/api/connections', json({ name, url, password }));
export const forgetConnection = (name: string) =>
  call<{ deleted: boolean }>(`/api/connections/${encodeURIComponent(name)}`, { method: 'DELETE' });

export interface DbAnswer {
  ok: boolean;
  dialect: string | null;
  version: string | null;
  tables: string[];
  more: boolean;
  missing: string[];
  error: string | null;
  url: string;
}

export const testDb = (url: string, parameters: [string, string][], secrets: Secrets) =>
  call<DbAnswer>('/api/db/test', json({ url, parameters, secrets }));

/** The parameter holding a connection's URL, and the one for its password. */
export const urlParam = (name: string) => `${name}_URL`;
export const passwordParam = (name: string) => `${name}_PASSWORD`;
/** What a step's `url` holds to use a connection. */
export const connectionRef = (name: string) => tomlString(`\${${urlParam(name)}}`);

const SERVER_URL = /^(postgres|postgresql|mysql|mariadb):\/\/(?:([^:@/]*)(?::([^@]*))?@)?([^:/?]*)(?::(\d+))?(?:\/([^?]*))?/i;

export function parseConnection(param: string, url: string): Connection | null {
  if (!param.endsWith('_URL') || param.length <= 4) return null;
  const name = param.slice(0, -4);
  const lite = /^sqlite:(?:\/\/)?(.*)$/i.exec(url);
  if (lite) return { name, kind: 'sqlite', host: '', port: '', database: '', user: '', file: lite[1] };
  const flake = /^snowflake:\/\/([A-Za-z0-9_]*)\/?$/i.exec(url);
  if (flake) return { name, kind: 'snowflake', host: '', port: '', database: '', user: '', file: '', connection: flake[1] };
  const m = SERVER_URL.exec(url);
  if (!m) return null;
  const scheme = m[1].toLowerCase();
  const kind: DbKind = scheme.startsWith('postgres') ? 'postgres' : (scheme as DbKind);
  return {
    name,
    kind,
    host: m[4] ?? '',
    port: m[5] ?? '',
    database: decodeURIComponent(m[6] ?? ''),
    user: decodeURIComponent(m[2] ?? ''),
    file: '',
  };
}

/** The URL, with the password as `${NAME_PASSWORD}` (never written into the file). */
export function connectionUrl(c: Connection, withPassword: boolean): string {
  if (c.kind === 'sqlite') return `sqlite:${c.file}`;
  // The account and the credentials come from the server's environment.
  if (c.kind === 'snowflake') return `snowflake://${c.connection?.trim() ?? ''}`;
  const user = c.user ? encodeURIComponent(c.user) : '';
  const auth = user ? (withPassword ? `${user}:\${${passwordParam(c.name)}}@` : `${user}@`) : '';
  const portText = c.port.normalize('NFKC').trim();
  const port = portText ? `:${portText}` : '';
  return `${c.kind}://${auth}${c.host}${port}/${encodeURIComponent(c.database)}`;
}

export function connections(p: Pipeline): Connection[] {
  return p.parameters.map(([k, v]) => parseConnection(k, v)).filter((c): c is Connection => !!c);
}

/** Step types whose `url` names a database. */
export const DB_STEPS = new Set(['db-input', 'db-output', 'db-lookup', 'dimension', 'sql', 'check-table']);

// --- Values -------------------------------------------------------------

export type FieldKind = 'text' | 'bool' | 'int' | 'raw';

const BOOL_KEYS = new Set(['header', 'truncate', 'all', 'contains', 'reset', 'parallel', 'subfolders', 'to-file', 'overwrite', 'fail-if-none', 'fail-if-exists', 'append', 'keep-empty', 'compact', 'empty-elements', 'outer', 'execute', 'keep-input', 'insecure', 'trim']);
const INT_KEYS = new Set(['header-row', 'start', 'increment', 'max', 'retries', 'retry-wait', 'seconds', 'page-start', 'max-pages', 'repeat', 'threshold', 'limit', 'idle-ms', 'max-ms', 'max-rows', 'group-size', 'cert-days']);

/** How a setting is edited: text, a yes / no choice, a whole number or TOML. */
export function fieldKind(type: string, key: string): FieldKind {
  if(type==='db-query'&&key==='batch-size') return 'int';
  if(type==='external-udf'&&['fuel','batch-size','timeout-ms','max-bytes'].includes(key)) return 'int';
  if(type==='unit-convert'&&key==='into') return 'text';
  if((type==='unit-convert'&&key==='scale')||(type==='hierarchy'&&key==='max-depth')) return 'int';
  if(type==='hierarchy'&&key==='include-self') return 'bool';
  if ((key === 'wait' && (type === 'pipeline' || type === 'workflow')) || BOOL_KEYS.has(key) || (key === 'keep' && (type === 'split' || type === 'json-explode'))) return 'bool';
  if ((key === 'required' && type === 'properties-input') || (key === 'content' && type === 'file-list')) return 'bool';
  if (INT_KEYS.has(key)) return 'int';
  if (RAW_KEYS.has(key) || (key === 'keep' && type === 'diff')) return 'raw';
  return 'text';
}
/** Settings that are lists or tables, edited as TOML. */
export const RAW_KEYS = new Set([
  'columns',
  'values',
  'cases',
  'keys',
  'right-keys',
  'group',
  'aggregates',
  'rules',
  'into',
  'defaults',
  'fields',
  'update',
  'update-all',
  'params',
  'headers',
  'urls',
  'arguments',
]);

/** Examples shown in empty TOML settings. */
export const EXAMPLES: Record<string, string> = {
  columns: '["店舗", "金額"]',
  keys: '["得意先コード"]',
  group: '["店舗"]',
  aggregates: '{ "合計" = "sum(金額)" }',
  values: '["得意先名"]',
  rules: '[{ column = "金額", required = true }]',
  cases: '{ "東京" = "東日本" }',
  params: '{ YM = "${YM}" }',
  arguments: '["202612"]',
  headers: '{ Authorization = "Bearer ${API_TOKEN}" }',
  urls: '["https://example.com/"]',
};

/** TOML basic string for `s`. */
export function tomlString(s: string): string {
  return (
    '"' +
    s.replace(/[\\"\u0000-\u001f\u007f]/g, (c) => {
      const esc: Record<string, string> = { '\\': '\\\\', '"': '\\"', '\n': '\\n', '\t': '\\t', '\r': '\\r' };
      return esc[c] ?? `\\u${c.charCodeAt(0).toString(16).padStart(4, '0')}`;
    }) +
    '"'
  );
}

/** The text of a TOML basic or literal string, or null for any other value. */
export function plainString(v: string): string | null {
  const t = v.trim();
  if (/^'[^'\n]*'$/.test(t)) return t.slice(1, -1);
  if (!/^"(?:[^"\\\n]|\\.)*"$/.test(t)) return null;
  try {
    // Basic strings use the same escapes as JSON, apart from \U and \e.
    return JSON.parse(t.replace(/\\U([0-9a-fA-F]{8})/g, (_, h) => `\\u{${h}}`)) as string;
  } catch {
    return null;
  }
}

// --- Layout -------------------------------------------------------------

export const NODE_W = 184;
export const NODE_H = 64;
const GAP_X = 120;
const GAP_Y = 40;
const MARGIN = 48;

/** Places steps without a position: by depth along the hops, left to right. */
export function placeMissing(p: Pipeline): Record<string, [number, number]> {
  const layout = { ...p.layout };
  const missing = p.steps.filter((s) => !layout[s.name]);
  if (!missing.length) return layout;
  const depth = depths(p);
  const used = new Map<number, number>();
  for (const s of p.steps) {
    if (!layout[s.name]) continue;
    const d = depth.get(s.name) ?? 0;
    used.set(d, (used.get(d) ?? 0) + 1);
  }
  // Placed steps of an imported file may sit anywhere; new ones go below them.
  const bottom = Object.values(layout).reduce((m, [, y]) => Math.max(m, y + NODE_H + GAP_Y), MARGIN);
  for (const s of missing) {
    const d = depth.get(s.name) ?? 0;
    const row = used.get(d) ?? 0;
    used.set(d, row + 1);
    const base = Object.keys(p.layout).length ? bottom : MARGIN;
    layout[s.name] = [MARGIN + d * (NODE_W + GAP_X), base + row * (NODE_H + GAP_Y)];
  }
  return layout;
}

/** Each step's column: the longest run of hops leading to it (loops stop after one pass per step). */
function depths(p: Pipeline): Map<string, number> {
  const depth = new Map<string, number>(p.steps.map((s) => [s.name, 0]));
  for (let i = 0; i < p.steps.length; i++) {
    let changed = false;
    for (const h of p.hops) {
      const d = (depth.get(h.from) ?? 0) + 1;
      if (depth.has(h.to) && d > (depth.get(h.to) ?? 0)) {
        depth.set(h.to, d);
        changed = true;
      }
    }
    if (!changed) break;
  }
  return depth;
}

/**
 * Lays every step out again: columns by depth along the hops, and in each
 * column the steps in the order of the steps that feed them, so hops cross
 * as little as they can.
 */
export function arrange(p: Pipeline): Record<string, [number, number]> {
  const depth = depths(p);
  const columns: string[][] = [];
  for (const s of p.steps) (columns[depth.get(s.name) ?? 0] ??= []).push(s.name);
  const row = new Map<string, number>();
  const layout: Record<string, [number, number]> = {};
  columns.forEach((names, d) => {
    if (!names) return;
    const order = names.map((name, i) => {
      const from = p.hops.filter((h) => h.to === name && row.has(h.from)).map((h) => row.get(h.from)!);
      return { name, key: from.length ? from.reduce((a, b) => a + b, 0) / from.length : Infinity, i };
    });
    order.sort((a, b) => a.key - b.key || a.i - b.i);
    order.forEach(({ name }, r) => {
      row.set(name, r);
      layout[name] = [MARGIN + d * (NODE_W + GAP_X), MARGIN + r * (NODE_H + GAP_Y)];
    });
  });
  return layout;
}

/** A name not used by any step: `CSV 入力`, `CSV 入力 2`, ... */
export function freeName(p: Pipeline, base: string): string {
  const names = new Set(p.steps.map((s) => s.name));
  if (!names.has(base)) return base;
  for (let i = 2; ; i++) if (!names.has(`${base} ${i}`)) return `${base} ${i}`;
}

/** Renames a step everywhere it is named: hops, layout and settings that name it. */
/** Settings that name another step, by step type. */
export const STEP_REFS: Record<string, string[]> = {
  join: ['left', 'right'],
  lookup: ['from'],
  reconcile: ['from'],
  append: ['head', 'tail'],
  diff: ['reference', 'compare'],
  switch: ['default'],
  sql: ['with'],
};

/**
 * Renames the table `from` in an SQL text: after FROM or JOIN and in front of
 * a column. Text in quotes and columns of the same name stay.
 */
export function renameTable(sql: string, from: string, to: string): string {
  const name = /^[\p{L}_][\p{L}\p{N}_]*$/u.test(to) ? to : `"${to.replaceAll('"', '""')}"`;
  const parts = sql.match(/'(?:[^']|'')*'|"(?:[^"]|"")*"|--[^\n]*|\/\*[\s\S]*?\*\/|[\p{L}\p{N}_$]+|\s+|[\s\S]/gu) ?? [];
  let before = '';
  // The list after FROM: `FROM a, b`.
  let tables = false;
  return parts
    .map((part, i) => {
      if (!part.trim() || part.startsWith('--') || part.startsWith('/*')) return part;
      const word = part.startsWith('"') ? part.slice(1, -1).replaceAll('""', '"') : part;
      const start = /^(from|join)$/i.test(before) || (tables && before === ',');
      if (/^from$/i.test(part)) tables = true;
      else if (/^(where|group|order|having|limit|select|on|union|\()$/i.test(part)) tables = false;
      const column = before === '.';
      before = part;
      return word === from && !column && (start || parts[i + 1] === '.') ? name : part;
    })
    .join('');
}

/**
 * Renames the step `from` to `to`: in hops, the layout and the settings that
 * name a step (`STEP_REFS`, and the next steps in a switch's `cases`). Other
 * settings are left alone even when they hold the same text, such as a table
 * or a file called like the step.
 */
export function renameStep(p: Pipeline, from: string, to: string): Pipeline {
  const wf = kindOf(p) === 'workflow';
  const field = (step: Step, f: Field): Field => {
    const type = step.type;
    if (wf) return f;
    if (type === 'sql' && f.key === 'sql') {
      const read = p.hops.some((h) => h.from === from && h.to === step.name);
      const sql = plainString(f.value);
      return read && sql !== null ? { ...f, value: tomlString(renameTable(sql, from, to)) } : f;
    }
    if (STEP_REFS[type]?.includes(f.key)) return plainString(f.value) === from ? { ...f, value: tomlString(to) } : f;
    if (type === 'switch' && f.key === 'cases') return { ...f, value: renameCaseTargets(f.value, from, to) };
    return f;
  };
  return {
    ...p,
    steps: p.steps.map((s) => ({
      ...s,
      name: s.name === from ? to : s.name,
      fields: s.fields.map((f) => field(s, f)),
    })),
    hops: p.hops.map((h) => ({ ...h, from: h.from === from ? to : h.from, to: h.to === from ? to : h.to })),
    layout: Object.fromEntries(Object.entries(p.layout).map(([k, v]) => [k === from ? to : k, v])),
    setting_notes: p.setting_notes?.map((note) => note.step === from ? { ...note, step: to } : note),
  };
}

/**
 * In an inline TOML table such as `{ "通常" = "売上処理" }`, replaces the
 * values (not the keys) that are the string `from`.
 */
export function renameCaseTargets(table: string, from: string, to: string): string {
  let out = '';
  let i = 0;
  let afterEquals = false;
  while (i < table.length) {
    const c = table[i];
    if (c === '"' || c === "'") {
      let j = i + 1;
      while (j < table.length && table[j] !== c && table[j] !== '\n') j += c === '"' && table[j] === '\\' ? 2 : 1;
      const token = table.slice(i, j + 1);
      out += afterEquals && plainString(token) === from ? tomlString(to) : token;
      afterEquals = false;
      i = j + 1;
      continue;
    }
    if (c === '=') afterEquals = true;
    else if (c === ',' || c === '{' || c === '}') afterEquals = false;
    out += c;
    i++;
  }
  return out;
}

export function removeStep(p: Pipeline, name: string): Pipeline {
  const layout = { ...p.layout };
  delete layout[name];
  return {
    ...p,
    steps: p.steps.filter((s) => s.name !== name),
    hops: p.hops.filter((h) => h.from !== name && h.to !== name),
    setting_notes: p.setting_notes?.filter((note) => note.step !== name),
    layout,
  };
}

/** File name for downloading: the pipeline's name, else `pipeline`. */
/** Writes a definition to a file that is not there yet. */
export const createFile = (path: string, pipeline: Pipeline) =>
  postJson<{ path: string; version: string }>('/api/pipeline/files/new', { path, pipeline });

export function fileName(p: Pipeline): string {
  const base = (p.name || 'pipeline').replace(/[\\/:*?"<>|]/g, '_').trim() || 'pipeline';
  return `${base}.hoppin.toml`;
}

// --- Column settings ----------------------------------------------------

/** Steps whose `columns` the column table edits, and how. */
export const COLUMN_STEPS: Record<string, 'keep' | 'drop' | 'name' | 'type'> = {
  select: 'keep',
  remove: 'drop',
  rename: 'name',
  cast: 'type',
};

export const CAST_TYPES = ['string', 'integer', 'decimal(18,2)', 'float', 'boolean', 'date', 'timestamp'];

type Token = { kind: 'str' | 'bare' | 'punct'; text: string };

/** Strings, bare keys and `[ ] { } = ,` of an inline TOML value; null for anything else. */
function tokens(v: string): Token[] | null {
  const out: Token[] = [];
  let i = 0;
  while (i < v.length) {
    const c = v[i];
    if (/\s/.test(c)) {
      i++;
    } else if ('[]{}=,'.includes(c)) {
      out.push({ kind: 'punct', text: c });
      i++;
    } else if (c === '"' || c === "'") {
      let j = i + 1;
      while (j < v.length && v[j] !== c && v[j] !== '\n') j += c === '"' && v[j] === '\\' ? 2 : 1;
      const text = plainString(v.slice(i, j + 1));
      if (text === null) return null;
      out.push({ kind: 'str', text });
      i = j + 1;
    } else {
      const m = /^[A-Za-z0-9_-]+/.exec(v.slice(i));
      if (!m) return null;
      out.push({ kind: 'bare', text: m[0] });
      i += m[0].length;
    }
  }
  return out;
}

/** `["a", "b"]` → `["a", "b"]`; null if `v` is not a list of strings. */
export function stringList(v: string): string[] | null {
  if (!v.trim()) return [];
  const t = tokens(v);
  if (!t || t[0]?.text !== '[' || t[t.length - 1]?.text !== ']') return null;
  const out: string[] = [];
  for (let i = 1; i < t.length - 1; i++) {
    if (t[i].kind !== 'str') return null;
    out.push(t[i].text);
    if (t[i + 1].text === ',') i++;
    else if (i + 1 !== t.length - 1) return null;
  }
  return out;
}

/** `{ "a" = "b" }` → `[["a", "b"]]`; null if `v` is not a table of strings. */
export function stringTable(v: string): [string, string][] | null {
  if (!v.trim()) return [];
  const t = tokens(v);
  if (!t || t[0]?.text !== '{' || t[t.length - 1]?.text !== '}') return null;
  const out: [string, string][] = [];
  for (let i = 1; i < t.length - 1; i += 3) {
    const [k, eq, val] = [t[i], t[i + 1], t[i + 2]];
    if (k.kind === 'punct' || eq?.text !== '=' || val?.kind !== 'str') return null;
    out.push([k.text, val.text]);
    if (t[i + 3]?.text === ',') i++;
    else if (i + 3 !== t.length - 1) return null;
  }
  return out;
}

export const listToml = (xs: string[]) => (xs.length ? `[${xs.map(tomlString).join(', ')}]` : '');
export const tableToml = (pairs: [string, string][]) =>
  pairs.length ? `{ ${pairs.map(([k, v]) => `${tomlString(k)} = ${tomlString(v)}`).join(', ')} }` : '';

/** Quote any input column for Hoppin expressions, including spaces and backticks. */
export const columnExpression = (name: string) => `\`${name.replaceAll('`', '``')}\``;

/** The step whose rows come into `step` (the first, if several). */
export const inputOf = (p: Pipeline, step: string): string | null => p.hops.find((h) => h.to === step)?.from ?? null;
