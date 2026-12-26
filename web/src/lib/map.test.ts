import { describe, expect, it } from 'vitest';
import { around, graph, layout, reach, type MapAnswer, type MapEdge, type MapNode } from './map';

const node = (id: string, kind: MapNode['kind'], label = id): MapNode => ({
  id, kind, label, detail: '', path: null, steps: [], problem: null,
});
const map: MapAnswer = {
  folder: '/x',
  nodes: [node('load', 'pipeline'), node('report', 'pipeline'), node('send', 'pipeline'), node('t', 'table'), node('f', 'files'), node('g', 'files'), node('s', 'schedule')],
  edges: [
    { from: 'load', to: 't', kind: 'append' },
    { from: 't', to: 'report', kind: 'read' },
    { from: 'report', to: 'f', kind: 'write' },
    { from: 'f', to: 'g', kind: 'match' },
    { from: 'g', to: 'send', kind: 'read' },
    { from: 's', to: 'load', kind: 'starts' },
  ],
  unknown: [],
  more: false,
};

describe('the map', () => {
  it('links jobs through what they write and read', () => {
    const jobs = graph(map, 'jobs');
    expect(jobs.nodes.map((n) => n.id)).toEqual(['load', 'report', 'send', 's']);
    expect(jobs.edges.map((e) => `${e.from}>${e.to}:${e.kind}`)).toEqual(['s>load:starts', 'load>report:data', 'report>send:data']);
  });
  it('shows tables and files but no schedules in the data flow', () => {
    const data = graph(map, 'data');
    expect(data.nodes.map((n) => n.id)).not.toContain('s');
    expect(data.edges.some((e) => e.kind === 'starts')).toBe(false);
  });
  it('follows links both ways', () => {
    expect([...reach(map.edges, 'report', 'up')].sort()).toEqual(['load', 's', 't']);
    expect([...reach(map.edges, 'report', 'down')].sort()).toEqual(['f', 'g', 'send']);
    expect(around(map.nodes, map.edges, 'repor').size).toBe(7);
  });
  it('places a chain left to right and survives a loop', () => {
    const loop: MapEdge[] = [
      { from: 'a', to: 'b', kind: 'call' },
      { from: 'b', to: 'c', kind: 'call' },
      { from: 'c', to: 'a', kind: 'call' },
    ];
    const placed = layout(['a', 'b', 'c'], loop);
    const x = Object.fromEntries(placed.nodes.map((n) => [n.id, n.x]));
    expect(x.a).toBeLessThan(x.b);
    expect(x.b).toBeLessThan(x.c);
  });
});
