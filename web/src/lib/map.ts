// The map: how definitions depend on each other through tables, files,
// calls and schedules, and how to lay that out.

import { ApiError } from './api';
import { matchesAll } from './pipeline';

export type NodeKind = 'pipeline' | 'workflow' | 'table' | 'files' | 'folder' | 'schedule';
export type EdgeKind = 'read' | 'append' | 'change' | 'delete' | 'wipe' | 'write' | 'remove' | 'call' | 'starts' | 'match' | 'data';

export interface MapNode {
  id: string;
  kind: NodeKind;
  label: string;
  detail: string;
  path: string | null;
  steps: string[];
  problem: string | null;
}
export interface MapEdge {
  from: string;
  to: string;
  kind: EdgeKind;
}
export interface MapAnswer {
  folder: string;
  nodes: MapNode[];
  edges: MapEdge[];
  unknown: { node: string; name: string }[];
  more: boolean;
}

export interface LineageNode {
  step: string;
  column: string;
  status: string;
}
export interface Segment {
  path: string;
  step: string;
  column: string;
  nodes: LineageNode[];
  sources: { step: string; place: string; writers: { path: string; step: string }[] }[];
  error: string | null;
}
export interface Trace {
  segments: Segment[];
  truncated: boolean;
}

/** `data`: the tables and files. `jobs`: only what runs, and in what order. */
export type MapMode = 'data' | 'jobs';

const isDefinition = (n: MapNode) => n.kind === 'pipeline' || n.kind === 'workflow';

/** The graph one mode shows. In `jobs`, a definition that writes what
 * another reads is linked to it directly. */
export function graph(map: MapAnswer, mode: MapMode): { nodes: MapNode[]; edges: MapEdge[] } {
  if (mode === 'data') {
    const used = new Set(map.edges.flatMap((e) => [e.from, e.to]));
    return {
      nodes: map.nodes.filter((n) => n.kind !== 'schedule' && (isDefinition(n) || used.has(n.id))),
      edges: map.edges.filter((e) => e.kind !== 'starts'),
    };
  }
  const nodes = map.nodes.filter((n) => isDefinition(n) || n.kind === 'schedule');
  const writers = new Map<string, string[]>();
  for (const e of map.edges) {
    if (['append', 'change', 'write', 'wipe'].includes(e.kind)) writers.set(e.to, [...(writers.get(e.to) ?? []), e.from]);
  }
  for (const e of map.edges.filter((e) => e.kind === 'match')) {
    writers.set(e.to, [...(writers.get(e.to) ?? []), ...(writers.get(e.from) ?? [])]);
  }
  const edges = map.edges.filter((e) => e.kind === 'call' || e.kind === 'starts');
  const seen = new Set(edges.map((e) => `${e.from}\n${e.to}`));
  for (const e of map.edges.filter((e) => e.kind === 'read')) {
    for (const from of writers.get(e.from) ?? []) {
      const key = `${from}\n${e.to}`;
      if (from !== e.to && !seen.has(key)) {
        seen.add(key);
        edges.push({ from, to: e.to, kind: 'data' });
      }
    }
  }
  return { nodes, edges };
}

/** Everything that leads to `id`, or that `id` leads to. `id` itself is not in it. */
export function reach(edges: readonly MapEdge[], id: string, direction: 'up' | 'down'): Set<string> {
  const next = new Map<string, string[]>();
  for (const e of edges) {
    const [a, b] = direction === 'down' ? [e.from, e.to] : [e.to, e.from];
    next.set(a, [...(next.get(a) ?? []), b]);
  }
  const seen = new Set([id]);
  const queue = [id];
  for (let i = 0; i < queue.length; i++) {
    for (const n of next.get(queue[i]) ?? []) {
      if (!seen.has(n)) {
        seen.add(n);
        queue.push(n);
      }
    }
  }
  seen.delete(id);
  return seen;
}

/** The nodes matching `query`, with what they are linked to. */
export function around(nodes: readonly MapNode[], edges: readonly MapEdge[], query: string): Set<string> {
  const keep = new Set<string>();
  for (const n of nodes) {
    if (!matchesAll(query, n.label, n.detail, n.path ?? '')) continue;
    keep.add(n.id);
    for (const id of reach(edges, n.id, 'up')) keep.add(id);
    for (const id of reach(edges, n.id, 'down')) keep.add(id);
  }
  return keep;
}

export interface Placed {
  id: string;
  x: number;
  y: number;
}
export const NODE = { width: 190, height: 44, columnGap: 70, rowGap: 14 } as const;

/** Columns from left to right in the direction of the links; loops are broken
 * where found. Rows follow the average of what feeds them. */
export function layout(ids: readonly string[], edges: readonly MapEdge[]): { nodes: Placed[]; width: number; height: number } {
  const out = new Map<string, string[]>(ids.map((id) => [id, []]));
  for (const e of edges) if (out.has(e.from) && out.has(e.to)) out.get(e.from)!.push(e.to);
  // Depth first, without recursion: what closes a loop is left out.
  const state = new Map<string, 1 | 2>();
  const order: string[] = [];
  const back = new Set<string>();
  for (const root of ids) {
    if (state.has(root)) continue;
    const stack: [string, number][] = [[root, 0]];
    state.set(root, 1);
    while (stack.length) {
      const top = stack[stack.length - 1];
      const child = out.get(top[0])![top[1]++];
      if (child === undefined) {
        state.set(top[0], 2);
        order.push(top[0]);
        stack.pop();
      } else if (!state.has(child)) {
        state.set(child, 1);
        stack.push([child, 0]);
      } else if (state.get(child) === 1) back.add(`${top[0]}\n${child}`);
    }
  }
  order.reverse();
  const rank = new Map<string, number>(ids.map((id) => [id, 0]));
  const into = new Map<string, string[]>();
  for (const id of order) {
    for (const to of out.get(id)!) {
      if (back.has(`${id}\n${to}`)) continue;
      rank.set(to, Math.max(rank.get(to)!, rank.get(id)! + 1));
      into.set(to, [...(into.get(to) ?? []), id]);
    }
  }
  const columns: string[][] = [];
  for (const id of ids) (columns[rank.get(id)!] ??= []).push(id);
  const row = new Map<string, number>();
  const nodes: Placed[] = [];
  let height = 0;
  columns.forEach((column, x) => {
    const want = (id: string) => {
      const from = into.get(id);
      return from ? from.reduce((sum, f) => sum + (row.get(f) ?? 0), 0) / from.length : Number.MAX_SAFE_INTEGER;
    };
    column
      .map((id, i) => ({ id, i, w: want(id) }))
      .sort((a, b) => a.w - b.w || a.i - b.i)
      .forEach(({ id }, y) => {
        row.set(id, y);
        nodes.push({ id, x: x * (NODE.width + NODE.columnGap), y: y * (NODE.height + NODE.rowGap) });
      });
    height = Math.max(height, column.length * (NODE.height + NODE.rowGap) - NODE.rowGap);
  });
  return { nodes, width: Math.max(0, columns.length * (NODE.width + NODE.columnGap) - NODE.columnGap), height };
}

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
  return answer as T;
}

export const loadMap = () => call<MapAnswer>('/api/map');
export const traceColumn = (path: string, step: string, column: string) => call<Trace>('/api/map/column', { path, step, column });
