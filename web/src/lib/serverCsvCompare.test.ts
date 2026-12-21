import { afterEach, describe, expect, it, vi } from 'vitest';
import { compareCsvOnServer } from './serverCsvCompare';
import { OutputCompareError } from './outputCompare';

afterEach(() => vi.unstubAllGlobals());

describe('server CSV comparison', () => {
  it('uploads files and maps keyed differences and truncated values', async () => {
    const fetcher = vi.fn().mockResolvedValue(new Response(JSON.stringify({ headers_match: true, compared_rows: 1, differences: 2, details: [
      {kind: 'value', key: ['abc'], key_truncated: [true], column: 2, column_name: 'value', before: 'old', before_truncated: true, after: 'new'},
      {kind: 'missing_before', key: ['z'], key_truncated: [false]},
    ] }), {status: 200, headers: {'content-type': 'application/json'}}));
    vi.stubGlobal('fetch', fetcher);
    const result = await compareCsvOnServer(new File(['id,v\n'], 'a.csv'), new File(['id,v\n'], 'b.csv'), ',', 'id');
    expect(fetcher.mock.calls[0][0]).toBe('/api/compare-csv?delimiter=comma&key=id');
    expect(fetcher.mock.calls[0][1].headers['x-hoppin-compare']).toBe('1');
    expect(result.differences).toEqual([
      {kind:'field', row:null, column:2, name:'value', before:'old…', after:'new', key:'abc…'},
      {kind:'missing-before', row:null, column:null, name:null, before:null, after:'', key:'z'},
    ]);
  });
  it('maps duplicate keys and malformed quoting to the existing messages', async () => {
    const request = vi.fn().mockResolvedValueOnce(new Response(JSON.stringify({error:'duplicate key'}), {status:400})).mockResolvedValueOnce(new Response(JSON.stringify({error:'invalid CSV quoting'}), {status:400}));
    vi.stubGlobal('fetch', request);
    const a = new File(['a'], 'a.csv');
    await expect(compareCsvOnServer(a, a, ',', 'id')).rejects.toMatchObject({code:'csvDuplicateKey'} satisfies Partial<OutputCompareError>);
    await expect(compareCsvOnServer(a, a, ',', undefined)).rejects.toMatchObject({code:'csvSyntax'} satisfies Partial<OutputCompareError>);
  });
});
