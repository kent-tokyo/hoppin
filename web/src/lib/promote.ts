// Moving definitions between environments (`/api/promote/*`).

import { ApiError } from './api';
import type { Finding } from './pipeline';

export interface Bundle {
  format: string;
  version: number;
  files: { path: string; text: string }[];
}
export interface Planned {
  path: string;
  status: 'new' | 'changed' | 'same';
  text: string;
  current: string;
  missing: string[];
  findings: Finding[];
  problem: string | null;
  base: string;
}

async function call<T>(url: string, body: unknown): Promise<T> {
  let res: Response;
  try {
    res = await fetch(url, { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify(body) });
  } catch {
    throw new ApiError('offline', true);
  }
  const answer = await res.json().catch(() => null);
  if (!res.ok) throw new ApiError(answer?.error ?? `HTTP ${res.status}`, false, answer?.code, answer?.params ?? {});
  return answer as T;
}

export const exportBundle = (paths: string[]) => call<{ bundle: Bundle; left_out: string[] }>('/api/promote/export', { paths });
export const checkBundle = (bundle: Bundle, keep_parameters: boolean) =>
  call<{ files: Planned[] }>('/api/promote/check', { bundle, keep_parameters });
export const applyBundle = (bundle: Bundle, keep_parameters: boolean, base: Record<string, string>) =>
  call<{ written: string[]; proposed: string[] }>('/api/promote/apply', { bundle, keep_parameters, base });

/** A chosen file's text as a bundle; throws when it is not one. */
export function readBundle(text: string): Bundle {
  let value: unknown = null;
  try {
    value = JSON.parse(text);
  } catch {
    // Told below.
  }
  const b = value as Bundle | null;
  if (b?.format !== 'hoppin-bundle' || !Array.isArray(b.files)) throw new Error('not a bundle');
  return b;
}

/** What can be applied: something to write, and nothing that stops it. */
export const appliable = (files: Planned[]) => files.every((f) => !f.problem) && files.some((f) => f.status !== 'same');
