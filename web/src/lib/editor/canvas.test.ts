import { describe, expect, it } from 'vitest';
import { copySteps, insertOnHop, pasteSteps } from './canvas';
import type { Pipeline } from '../pipeline';

const P: Pipeline = {
  kind: 'pipeline',
  name: '',
  description: null,
  parameters: [],
  steps: [
    { name: 'a', type: 'csv-input', fields: [] },
    { name: 'b', type: 'csv-input', fields: [] },
    { name: 'j', type: 'join', fields: [{ key: 'left', value: '"a"' }, { key: 'right', value: '"b"' }] },
  ],
  hops: [{ from: 'a', to: 'j', when: 'rows' }, { from: 'b', to: 'j', when: 'rows' }],
  layout: { a: [0, 0], b: [0, 100], j: [200, 0] },
};

describe('copy and paste', () => {
  it('renames the copies and the settings that name them', () => {
    const clip = copySteps(P, ['a', 'j'], P.layout)!;
    const { pipeline, names } = pasteSteps(P, clip, 24);
    expect(names).toEqual(['a 2', 'j 2']);
    const j = pipeline.steps.find((s) => s.name === 'j 2')!;
    expect(j.fields).toEqual([{ key: 'left', value: '"a 2"' }, { key: 'right', value: '"b"' }]);
    expect(pipeline.hops).toContainEqual({ from: 'a 2', to: 'j 2', when: 'rows' });
    expect(pipeline.layout['j 2']).toEqual([224, 24]);
    expect(P.steps).toHaveLength(3);
  });
});

describe('insert into a hop', () => {
  it('reconnects both sides and the reference to the source', () => {
    const added: Pipeline = { ...P, steps: [...P.steps, { name: 'f', type: 'filter', fields: [] }] };
    const out = insertOnHop(added, 0, 'f');
    expect(out.hops.slice(0, 2)).toEqual([{ from: 'a', to: 'f', when: 'rows' }, { from: 'f', to: 'j', when: 'rows' }]);
    expect(out.steps.find((s) => s.name === 'j')!.fields[0].value).toBe('"f"');
    expect(out.steps.find((s) => s.name === 'j')!.name).toBe('j');
  });
});
