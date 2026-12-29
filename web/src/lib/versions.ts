// Earlier versions of a definition file (`GET /api/versions`).

import { ApiError, waits } from './api';

export interface Version {
  id: number;
  at: number;
  by: string | null;
  how: 'saved' | 'created' | 'restored' | 'tags' | 'outside' | 'promoted';
}
export interface Versions {
  kept: boolean;
  versions: Version[];
  current: string;
}
export interface Changes {
  added: string[];
  removed: string[];
  changed: { step: string; keys: string[] }[];
  links: boolean;
  parameters: boolean;
  functions?: boolean;
  about: boolean;
}
export interface Compared {
  text: string;
  before: string;
  current: string;
  since_before: Changes;
  to_current: Changes;
}

export const same = (c: Changes) =>
  !c.added.length && !c.removed.length && !c.changed.length && !c.links && !c.parameters && !c.functions && !c.about;

async function call<T>(url: string, body?: unknown): Promise<T> {
  let res: Response;
  try {
    res = await fetch(
      url,
      body === undefined ? {} : { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify(body) },
    );
  } catch {
    throw new ApiError('offline', true);
  }
  const answer = await res.json().catch(() => null);
  if (!res.ok) throw new ApiError(answer?.error ?? `HTTP ${res.status}`, false, answer?.code, answer?.params ?? {});
  waits(res.status, answer);
  return answer as T;
}

export const loadVersions = (path: string) => call<Versions>(`/api/versions?path=${encodeURIComponent(path)}`);
export const compareVersion = (id: number) => call<Compared>(`/api/versions/${id}`);
export const restoreVersion = (id: number, current: string) => call<{ path: string }>(`/api/versions/${id}/restore`, { current });
