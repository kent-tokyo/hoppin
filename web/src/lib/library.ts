// The library: every pipeline and workflow in the folder hoppin serve was
// started in, narrowed by folder, tags, kind, last result and words.

import { ApiError, waits } from './api';
import { matchesAll, type FoundFile, type Kind } from './pipeline';
import { sortRows, type SortState } from './table';

export type LastResult = 'ok' | 'failed' | 'partial' | 'cancelled' | 'running';

export interface LastRun {
  id: number;
  at: number;
  result: LastResult;
}

export interface LibraryFile extends FoundFile {
  last_run: LastRun | null;
}

/** What narrowing and sorting need; steps only where they may be known. */
export interface Listed {
  path: string;
  name: string;
  description: string;
  tags: string[];
  kind: Kind;
  modified: number;
  last_run: LastRun | null;
  steps?: string[];
  types?: string[];
}

export interface LibraryAnswer {
  folder: string;
  files: LibraryFile[];
  more: boolean;
}

/** `failed` also finds partly written runs; `never`: no run is known. */
export type ResultFilter = '' | 'ok' | 'failed' | 'cancelled' | 'running' | 'never';

export interface Narrow {
  query: string;
  /** null: every folder; '': files at the top; 'a/b': that folder and those in it. */
  folder: string | null;
  /** Files with all of these. */
  tags: string[];
  kind: '' | Kind;
  result: ResultFilter;
}

export const everything = (): Narrow => ({ query: '', folder: null, tags: [], kind: '', result: '' });

/** The folder a file is in ('' at the top). */
export const folderOf = (path: string) => path.slice(0, Math.max(0, path.lastIndexOf('/')));

const inFolder = (path: string, folder: string | null) =>
  folder === null || (folder === '' ? !path.includes('/') : path.startsWith(`${folder}/`));

function hasResult(run: LastRun | null, want: ResultFilter): boolean {
  if (want === '') return true;
  if (want === 'never') return run === null;
  return run?.result === want || (want === 'failed' && run?.result === 'partial');
}

export function narrow<T extends Listed>(files: readonly T[], n: Narrow): T[] {
  return files.filter(
    (f) =>
      inFolder(f.path, n.folder) &&
      n.tags.every((t) => f.tags.includes(t)) &&
      (!n.kind || f.kind === n.kind) &&
      hasResult(f.last_run, n.result) &&
      matchesAll(n.query, f.path, f.name, f.description, ...f.tags, ...(f.steps ?? []), ...(f.types ?? [])),
  );
}

export interface FolderRow {
  path: string;
  name: string;
  depth: number;
  count: number;
}

/** Every folder holding files, parents first, with how many of `shown` are in it. */
export function folderTree(files: readonly Listed[], shown: readonly Listed[], lang?: string): FolderRow[] {
  const counts = new Map<string, number>();
  const each = (path: string, visit: (folder: string) => void) => {
    const parts = folderOf(path).split('/').filter(Boolean);
    parts.forEach((_, i) => visit(parts.slice(0, i + 1).join('/')));
  };
  for (const f of files) each(f.path, (d) => counts.set(d, 0));
  for (const f of shown) each(f.path, (d) => counts.set(d, (counts.get(d) ?? 0) + 1));
  const collator = new Intl.Collator(lang, { numeric: true });
  return [...counts]
    .map(([path, count]) => ({ path, parts: path.split('/'), count }))
    .sort((a, b) => {
      for (let i = 0; i < Math.min(a.parts.length, b.parts.length); i++) {
        if (a.parts[i] !== b.parts[i]) return collator.compare(a.parts[i], b.parts[i]) || (a.path < b.path ? -1 : 1);
      }
      return a.parts.length - b.parts.length;
    })
    .map(({ path, parts, count }) => ({ path, name: parts[parts.length - 1], depth: parts.length - 1, count }));
}

/** Tags of `shown` with how many files have each, plus the `chosen` ones. */
export function tagCounts(shown: readonly Listed[], chosen: readonly string[], lang?: string): { tag: string; count: number }[] {
  const counts = new Map<string, number>(chosen.map((t) => [t, 0]));
  for (const f of shown) for (const t of f.tags) counts.set(t, (counts.get(t) ?? 0) + 1);
  const collator = new Intl.Collator(lang, { numeric: true });
  return [...counts].map(([tag, count]) => ({ tag, count })).sort((a, b) => collator.compare(a.tag, b.tag));
}

/** Columns of the list that can be sorted. */
export const COL = { name: 0, run: 1, modified: 2 } as const;

export function sorted<T extends Listed>(files: readonly T[], state: SortState, lang?: string): T[] {
  return sortRows(
    files,
    state,
    (f, col) => (col === COL.name ? f.name : col === COL.run ? String(f.last_run?.at ?? '') : String(f.modified)),
    lang,
  );
}

/** The tags typed in a text box: separated by commas (also 、 and ，) or line ends. */
export function readTags(text: string): string[] {
  return [...new Set(text.split(/[,、，\n]/).map((t) => t.trim()).filter(Boolean))];
}

async function call<T>(url: string, body?: unknown): Promise<T> {
  let res: Response;
  try {
    res = await fetch(
      url,
      body === undefined
        ? {}
        : { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify(body) },
    );
  } catch {
    throw new ApiError('offline', true);
  }
  const answer = await res.json().catch(() => null);
  if (!res.ok) throw new ApiError(answer?.error ?? `HTTP ${res.status}`, false, answer?.code, answer?.params ?? {});
  waits(res.status, answer);
  return answer as T;
}

export interface Moved {
  /** null: not moved yet, `used_by` or `relative` need a look first. */
  path: string | null;
  used_by: string[];
  relative: string[];
}

export const loadLibrary = () => call<LibraryAnswer>('/api/library');
export const saveTags = (path: string, tags: string[]) =>
  call<{ tags: string[] }>('/api/pipeline/files/tags', { path, tags });
export const moveFile = (path: string, folder: string, confirm: boolean) =>
  call<Moved>('/api/pipeline/files/move', { path, folder, confirm });
