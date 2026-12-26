import { describe, expect, it } from 'vitest';
import { localSignature } from './autoColumns';
import { emptyPipeline, type Pipeline } from './pipeline';

const make = (first: string, file: string): Pipeline => ({
  ...emptyPipeline(),
  steps: [
    { name: 'in', type: first, fields: [{ key: 'file', value: file }] },
    { name: 'keep', type: 'filter', fields: [] },
  ],
  hops: [{ from: 'in', to: 'keep', when: 'rows' }],
});

describe('reading columns unasked', () => {
  it('is for local files only', () => {
    expect(localSignature(make('csv-input', '"sales.csv"'), 'keep')).not.toBeNull();
    expect(localSignature(make('csv-input', '"https://x/sales.csv"'), 'keep')).toBeNull();
    expect(localSignature(make('csv-input', ''), 'keep')).toBeNull();
    expect(localSignature(make('db-input', '"x"'), 'keep')).toBeNull();
    expect(localSignature(make('rest-input', '"x"'), 'keep')).toBeNull();
  });
});
