// Changes that wait for another person (`/api/approvals`).

import { ApiError, postJson } from './api';

export interface Proposal {
  id: number;
  path: string;
  at: number;
  by: string;
  how: string;
  status: 'open' | 'approved' | 'rejected';
  decided_by: string | null;
  /** Changes with the same number are approved or rejected together. */
  batch: number | null;
}
export interface Approvals {
  on: boolean;
  folders: string[];
  proposals: Proposal[];
}
export interface Shown extends Proposal {
  text: string;
  current: string;
  stale: boolean;
}

async function get<T>(url: string): Promise<T> {
  let res: Response;
  try {
    res = await fetch(url);
  } catch {
    throw new ApiError('offline', true);
  }
  const answer = await res.json().catch(() => null);
  if (!res.ok) throw new ApiError(answer?.error ?? `HTTP ${res.status}`, false, answer?.code, answer?.params ?? {});
  return answer as T;
}

export const loadApprovals = () => get<Approvals>('/api/approvals');
export const showProposal = (id: number) => get<Shown>(`/api/approvals/${id}`);
export const setFolders = (folders: string[]) => postJson<{ folders: string[] }>('/api/approvals/folders', { folders });
export const approve = (id: number) => postJson<{ path: string }>(`/api/approvals/${id}/approve`, {});
export const reject = (id: number) => postJson<{ rejected: number }>(`/api/approvals/${id}/reject`, {});
