import { describe, expect, it } from 'vitest';
import { lineage } from './lineage';
import { emptyPipeline, type Hop, type Pipeline } from './pipeline';

const pipe = (names: string[], hops: Hop[] = []): Pipeline => ({
  ...emptyPipeline(), steps: names.map((name) => ({ name, type: 'calc', fields: [] })), hops,
});

describe('definition lineage', () => {
  it('includes every connected input and branch with its route, not disconnected steps', () => {
    const hops: Hop[] = [
      { from: 'A', to: 'join', when: 'rows' }, { from: 'B', to: 'join', when: 'rows' },
      { from: 'join', to: 'filter', when: 'rows' }, { from: 'filter', to: 'yes', when: 'true' },
      { from: 'filter', to: 'no', when: 'false' }, { from: 'other', to: 'isolated', when: 'error' },
    ];
    expect(lineage(pipe(['A', 'B', 'join', 'filter', 'yes', 'no', 'other', 'isolated'], hops), 'join'))
      .toEqual({ upstream: hops.slice(0, 2), downstream: hops.slice(2, 5) });
  });
  it('uses the implicit sequential links used by the runner', () => {
    expect(lineage(pipe(['A', 'B', 'C']), 'B')).toEqual({
      upstream: [{ from: 'A', to: 'B', when: 'rows' }], downstream: [{ from: 'B', to: 'C', when: 'rows' }],
    });
  });
  it('terminates on cycles, ignores dangling edges and returns nothing for a missing step', () => {
    const hops: Hop[] = [{ from: 'A', to: 'B', when: 'rows' }, { from: 'B', to: 'A', when: 'rows' }, { from: 'B', to: 'missing', when: 'error' }];
    const p = pipe(['A', 'B'], hops);
    expect(lineage(p, 'A')).toEqual({ upstream: hops.slice(0, 2), downstream: hops.slice(0, 2) });
    expect(lineage(p, 'missing')).toEqual({ upstream: [], downstream: [] });
  });
});
