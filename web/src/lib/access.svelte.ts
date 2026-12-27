// Who is signed in, and the calls for users, roles and the files a user's
// roles let them see, run and change.

import { ApiError, waits, postJson } from './api';
import { i18n } from './i18n.svelte';
import type { LastRun } from './library';
import type { Pipeline, PreviewAnswer, Problem } from './pipeline';

export interface Me {
  /** Whether people sign in here at all. */
  users: boolean;
  name: string | null;
  admin: boolean;
  must_change: boolean;
}

export interface Can {
  view: boolean;
  run: boolean;
  edit: boolean;
}

export interface Grant extends Can {
  /** A file, or `folder/*`, or `folder/**`. */
  workflow: string;
}

export interface Role {
  name: string;
  grants: Grant[];
  parameters: string[];
  trusted: boolean;
}

export interface User {
  name: string;
  admin: boolean;
  roles: string[];
  must_change: boolean;
}

export interface WorkflowFile {
  path: string;
  name: string;
  description: string;
  tags: string[];
  kind: 'pipeline' | 'workflow';
  modified: number;
  last_run: LastRun | null;
  can: Can;
  parameters: [string, string][];
  problem: string | null;
  running: boolean;
}

export interface OpenedFile {
  path: string;
  version: string;
  pipeline: Pipeline;
  problem: Problem | null;
  can: Can;
  /** Files, connections and commands may be changed too. */
  trusted: boolean;
  /** Without that: the step types that may be added and changed. */
  free: string[];
  /** Why it cannot be changed although the role says so. */
  closed: string | null;
}

export interface FileRun {
  id: number;
  name: string;
  file: string;
  started_at: number;
  started_by: string | null;
  done: boolean;
  ok: boolean;
  state: 'ok' | 'rolled-back' | 'partial' | 'cancelled' | 'awaiting-review' | null;
  millis: number;
  read: number;
  written: number;
  rejected: number;
  problem: string | null;
  can_cancel: boolean;
}

async function call<T>(url: string, method = 'GET'): Promise<T> {
  let res: Response;
  try {
    res = await fetch(url, { method });
  } catch {
    throw new ApiError('offline', true);
  }
  const body = await res.json().catch(() => null);
  if (!res.ok) throw new ApiError(body?.error ?? `HTTP ${res.status}`, false, body?.code, body?.params ?? {});
  waits(res.status, body);
  return body as T;
}

const name = encodeURIComponent;

export const signIn = (user: string, password: string) => postJson<unknown>('/api/sign-in', { name: user, password });
export const signOut = () => call<unknown>('/api/sign-out', 'POST');
export const changePassword = (old: string, fresh: string) => postJson<unknown>('/api/password', { old, new: fresh });

export const usersAndRoles = () => call<{ users: User[]; roles: Role[] }>('/api/users');
/** Adds (`new`) or changes a user; adding answers a first password. */
export const saveUser = (u: { name: string; admin: boolean; roles: string[]; new?: boolean }) =>
  postJson<{ password: string | null }>('/api/users', u);
export const newPassword = (user: string) => call<{ password: string }>(`/api/users/${name(user)}/password`, 'POST');
export const removeUser = (user: string) => call<unknown>(`/api/users/${name(user)}`, 'DELETE');
export const saveRole = (r: Role) => postJson<unknown>('/api/roles', r);
export const removeRole = (role: string) => call<unknown>(`/api/roles/${name(role)}`, 'DELETE');

export const allowedFiles = () => call<WorkflowFile[]>('/api/allowed/workflows');
export const openAllowed = (path: string) => call<OpenedFile>(`/api/allowed/file?path=${name(path)}`);
export const saveAllowed = (path: string, version: string, pipeline: Pipeline) =>
  postJson<{ version: string }>('/api/allowed/file', { path, version, pipeline });
export const previewAllowed = (path: string, pipeline: Pipeline, step: string) =>
  postJson<PreviewAnswer>('/api/allowed/preview', { path, pipeline, step });
export const runAllowed = (path: string, parameters: [string, string][]) =>
  postJson<{ id: number }>('/api/allowed/run', { path, parameters });
export const allowedRuns = () => call<FileRun[]>('/api/allowed/runs');
export const cancelAllowed = (id: number) => call<unknown>(`/api/allowed/runs/${id}/cancel`, 'POST');

/** The message to show for a failed request, in the UI language if known. */
export function reason(e: unknown): string {
  if (!(e instanceof ApiError)) return String((e as Error)?.message ?? e);
  if (e.offline) return i18n.t('error.server');
  if (e.code && i18n.has(`acc.err.${e.code}`)) return i18n.t(`acc.err.${e.code}`, e.params);
  return e.message;
}

class Access {
  me = $state<Me | null>(null);
  /** The session ended while the page was open. */
  expired = $state(false);

  async load() {
    try {
      this.me = await call<Me>('/api/me');
    } catch {
      // Another page of the server (or none): as without users.
      this.me = { users: false, name: null, admin: true, must_change: false };
    }
    this.expired = false;
  }

  /** After signing in: someone else must not see what is on the page. */
  async signedIn() {
    const before = this.me?.name;
    if (before) {
      const now = await call<Me>('/api/me');
      if (now.name !== before || now.must_change) location.reload();
    }
    await this.load();
  }
}

export const access = new Access();
