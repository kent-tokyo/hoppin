import { describe, expect, it } from 'vitest';
import { suggestColumnNames } from './columnSuggestions';

describe('conservative column suggestions', () => {
  it('matches case and width without modifying existing mappings', () => {
    const result = suggestColumnNames(['id', '店舗', 'code'], 'ID\r\n店舗\r\nＣＯＤＥ', [['店舗', 'shop']]);
    expect(result).toEqual({pairs:[['店舗', 'shop'], ['id', 'ID'], ['code', 'ＣＯＤＥ']], added:2});
  });
  it('skips ambiguous source and target names', () => {
    expect(suggestColumnNames(['id', 'ID'], 'Id', []).added).toBe(0);
    expect(suggestColumnNames(['id'], 'ID\nｉｄ', []).added).toBe(0);
  });
  it('does not generate a target that another source or existing mapping produces', () => {
    const result = suggestColumnNames(['id', 'other'], 'ID\nOTHER', [['missing', 'ID']]);
    expect(result.pairs).toEqual([['missing', 'ID'], ['other', 'OTHER']]);
    expect(result.added).toBe(1);
    expect(suggestColumnNames(['id', 'ID'], 'ID', []).added).toBe(0);
    expect(suggestColumnNames(['id'], 'ID', [['missing', 'ｉｄ']]).added).toBe(0);
  });
  it('skips empty and whitespace-edged names rather than changing them', () => {
    expect(suggestColumnNames([' id', 'code'], ' ID\n CODE ', []).added).toBe(0);
  });
  it('never overwrites manual mappings and is idempotent', () => {
    const first = suggestColumnNames(['id','code'], 'ID\nCODE', [['id','manual']]);
    expect(first).toEqual({pairs:[['id','manual'],['code','CODE']],added:1});
    expect(suggestColumnNames(['id','code'], 'ID\nCODE', first.pairs)).toEqual({pairs:first.pairs,added:0});
    expect(suggestColumnNames(['id'], 'ID', [['id','one'],['id','two']]).added).toBe(0);
  });
});
