// Types and calls for the hoppin-server API.

export type ColumnType = 'empty' | 'boolean' | 'integer' | 'decimal' | 'date' | 'timestamp' | 'string';

export interface ColumnStats {
  name: string;
  type: ColumnType;
  nulls: number;
  values: number;
  max_chars: number;
  max_precision: number;
  max_scale: number;
  non_ascii: boolean;
  formatted_numbers: number;
  overridden: boolean;
  type_errors: number;
  first_type_error_line: number | null;
}

export interface ProfileOptions {profileSampling?: 'first'|'reservoir'; profileSize?:number; profileSeed?:number|string}
export interface ProfileColumn {
  column:string;inferred_type:string;null_rate:number;unique_rate:number;anomalies:number;primary_key_candidate:boolean;findings:string[];
  min:number|null;max:number|null;q1:number|null;median:number|null;q3:number|null;mean:number|null;stddev:number|null;
  numeric_count:number;null_count:number;distinct_count:number;
  histogram:{lower:number;upper:number;count:number}[];
  top_values:{value:string;count:number;truncated:boolean}[];other_count:number;
}
export interface ProfileReport {
  rows_seen:number;sampled_rows:number;complete:boolean;duplicate_rows:number;columns:ProfileColumn[];
  sampling:'first'|'reservoir';seed:string;memory_limited:boolean;sample_limit:number;
}
export function profileParams(q:URLSearchParams,o:ProfileOptions) {
  if(o.profileSampling) q.set('profile_sampling',o.profileSampling);
  if(o.profileSize!==undefined) q.set('profile_size',String(o.profileSize));
  if(o.profileSeed!==undefined) q.set('profile_seed',String(o.profileSeed));
}

export interface Preview {
  schema?: import("./schemaDrift").InputSchema;
  profile?: ProfileReport;
  file: string;
  bytes: number;
  encoding: string;
  encoding_reason: string;
  encoding_confidence: 'high' | 'medium' | 'low';
  encoding_alternatives: string[];
  delimiter: string;
  delimiter_char: string;
  header: boolean;
  rows: number;
  invalid_rows: number;
  invalid_examples: { line: number; reason: string }[];
  mojibake_rows: number;
  mojibake_examples: { line: number; column: string; kind: string }[];
  period: string | null;
  columns: ColumnStats[];
  warnings: string[];
  elapsed_ms: number;
  headers: string[];
  sample: { line: number; fields: string[] }[];
  issues: Issue[];
  /** Set when the file is laid out as a report. */
  layout?: ReportLayout;
}

/** A count and the first line numbers. */
export interface LineList {
  count: number;
  lines: number[];
}

export interface ReportLayout {
  headers: string[];
  header_lines: number[];
  data: number;
  preamble: LineList;
  repeated_header: LineList;
  footer: LineList;
  possible_totals: LineList;
  invalid: LineList;
}

/** A warning, isolated row or suspected mojibake. `text` is the English original. */
export interface Issue {
  code: string;
  params?: Record<string, string>;
  text: string;
}

export interface ReadOptions extends ProfileOptions {
  encoding: string; // '' = detect
  delimiter: string; // '' = detect
}

/** Encodings the server accepts, in the order the picker shows them. */
export const ENCODINGS = [
  ['utf-8', 'UTF-8'],
  ['utf-8-bom', 'UTF-8 (BOM)'],
  ['utf-16le', 'UTF-16 LE'],
  ['utf-16be', 'UTF-16 BE'],
  ['cp932', 'Shift_JIS (CP932)'],
  ['euc-jp', 'EUC-JP'],
  ['gbk', 'GBK'],
  ['gb18030', 'GB18030'],
  ['big5', 'Big5'],
  ['cp949', 'EUC-KR (CP949)'],
  ['windows-1250', 'Windows-1250 (Central European)'],
  ['iso-8859-2', 'ISO-8859-2 (Latin-2)'],
  ['windows-1252', 'Windows-1252 (Western European)'],
  ['iso-8859-15', 'ISO-8859-15 (Latin-9)'],
  ['windows-1251', 'Windows-1251 (Cyrillic)'],
  ['windows-1253', 'Windows-1253 (Greek)'],
  ['windows-1254', 'Windows-1254 (Turkish)'],
  ['windows-1257', 'Windows-1257 (Baltic)'],
] as const;

export function encodingLabel(name: string): string {
  return ENCODINGS.find(([v]) => v === name)?.[1] ?? name;
}

/** The language a legacy encoding is written in, so CJK text in the data gets its own glyph shapes. */
export function dataLang(encoding: string, fallback: string): string {
  switch (encoding) {
    case 'cp932':
    case 'euc-jp':
      return 'ja';
    case 'gbk':
    case 'gb18030':
      return 'zh-Hans';
    case 'big5':
      return 'zh-Hant';
    case 'cp949':
      return 'ko';
    default:
      return fallback;
  }
}

export const DELIMITERS = [',', '\t', ';', '|'] as const;

const DELIMITER_PARAM: Record<string, string> = { ',': 'comma', '\t': 'tab', ';': 'semicolon', '|': 'pipe' };

export class ApiError extends Error {
  constructor(
    message: string,
    readonly offline = false,
    /** For the UI to show the error in its language. */
    readonly code?: string,
    readonly params: Record<string, string> = {},
  ) {
    super(message);
    // The session ended: the page asks to sign in again.
    if (code === 'sign_in' && typeof window !== 'undefined') window.dispatchEvent(new Event('hoppin:sign-in'));
  }
}

export async function post<T>(url: string, file: File): Promise<T> {
  let res: Response;
  try {
    res = await fetch(url, { method: 'POST', body: file });
  } catch {
    throw new ApiError('offline', true);
  }
  const body = await res.json().catch(() => null);
  if (!res.ok) throw new ApiError(body?.error ?? `HTTP ${res.status}`, false, body?.code, body?.params ?? {});
  return body as T;
}

export async function inspectFile(file: File, opts: ReadOptions, lang: string): Promise<Preview> {
  const q = new URLSearchParams({ name: file.name, lang });
  profileParams(q,opts);
  if (opts.encoding) q.set('encoding', opts.encoding);
  if (opts.delimiter) q.set('delimiter', DELIMITER_PARAM[opts.delimiter] ?? opts.delimiter);
  return post<Preview>(`/api/inspect?${q}`, file);
}

export async function health(): Promise<{ version: string } | null> {
  try {
    const res = await fetch('/api/health');
    return res.ok ? await res.json() : null;
  } catch {
    return null;
  }
}

export function humanBytes(n: number, locale: string): string {
  const units = ['B', 'KB', 'MB', 'GB'];
  let v = n;
  let u = 0;
  while (v >= 1024 && u < units.length - 1) {
    v /= 1024;
    u++;
  }
  const num = new Intl.NumberFormat(locale, { maximumFractionDigits: u === 0 ? 0 : 1 }).format(v);
  return `${num} ${units[u]}`;
}

/** `202611` → `2026-11`, `2026` stays. */
export function formatPeriod(p: string): string {
  return p.length === 6 ? `${p.slice(0, 4)}-${p.slice(4)}` : p;
}

// Period replace ("洗い替え") review.

export interface FoundFile {
  name: string;
  path: string;
  months: string[];
  bytes: number;
}

export interface ReplaceForm {
  folder: string;
  pattern: string;
  table: string;
  period_kind: 'month' | 'date';
  period_column: string;
  columns: string[];
  sum_columns: string[];
  period: string;
  on_missing: 'skip' | 'error' | 'delete';
  same_month: 'all' | 'error';
  skip_unrecognized: boolean;
  period_from_name: string;
  today: string;
  /** Named Snowflake connection, or empty. */
  connection: string;
}

export interface MonthRow {
  month: string;
  action: 'replace' | 'skip' | 'delete';
  files: string[];
}

export interface PlanAnswer {
  plan: {
    months: MonthRow[];
    run_month: string;
    unknown_files: string[];
    duplicate_files: string[];
    sql: string;
    text: string;
    /** What was reviewed; empty when there is nothing to run. */
    digest: string;
  };
  command: string;
  command_execute: string;
}

export async function postJson<T>(url: string, body: unknown): Promise<T> {
  let res: Response;
  try {
    res = await fetch(url, {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify(body),
    });
  } catch {
    throw new ApiError('offline', true);
  }
  const json = await res.json().catch(() => null);
  if (!res.ok) throw new ApiError(json?.error ?? `HTTP ${res.status}`, false, json?.code, json?.params ?? {});
  waits(res.status, json);
  return json as T;
}

export function findFiles(folder: string, pattern: string) {
  return postJson<{ files: FoundFile[]; headers: string[] }>('/api/replace/files', { folder, pattern });
}

export function planReplace(form: ReplaceForm) {
  return postJson<PlanAnswer>('/api/replace/plan', form);
}

export interface RunAnswer {
  rows: number;
  /** The same load was already in place. */
  unchanged: boolean;
  load_id: string;
}

export function runReplace(form: ReplaceForm, digest: string) {
  return postJson<RunAnswer>('/api/replace/run', { form, digest });
}

/** The report of `hoppin verify-migration --json`. */
export interface MigrationReport {
  verdict: 'passed' | 'different' | 'incomplete' | 'error';
  checks: {
    name: string;
    command: string;
    verdict: MigrationReport['verdict'];
    report: unknown;
    error: string | null;
  }[];
}

export function verifyMigration(path: string) {
  return postJson<MigrationReport>('/api/verify-migration', { path });
}

/** A change that was not written but waits for another person (status 202). */
export function waits(status: number, body: unknown) {
  if (status === 202 && (body as { proposed?: number } | null)?.proposed) throw new ApiError('proposed', false, 'proposed');
}
