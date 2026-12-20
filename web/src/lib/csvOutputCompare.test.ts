import { describe, expect, it } from 'vitest';
import { compareCsvText, MAX_CSV_FIELDS, parseCsv } from './csvOutputCompare';
import { MAX_SHOWN_DIFFERENCES, OutputCompareError } from './outputCompare';

describe('CSV output comparison', () => {
  it('compares parsed fields with quoted commas, newlines, doubled quotes and UTF-8', () => {
    const a = '名前,内容\r\n東京,"a,b\n二行"\r\n大阪,"a""b"\r\n';
    const b = '名前,内容\n"東京","a,b\n二行"\n大阪,"a""b"';
    expect(compareCsvText(a, b, ',').differing).toBe(0);
  });
  it('compares exact field values and reports missing records', () => {
    const r = compareCsvText('id,value\n1,2.0\n2,x\n', 'id,value\n1,2\n', ',');
    expect(r.comparedRows).toBe(1);
    expect(r.differences).toEqual([
      {kind:'field',row:1,column:2,name:'value',before:'2.0',after:'2'},
      {kind:'missing-after',row:2,column:null,name:null,before:'',after:null},
    ]);
  });
  it('reports headers without comparing data when names or order differ', () => {
    const r = compareCsvText('a,b\n1,2', 'b,a\n1,2', ',');
    expect(r.headersMatch).toBe(false);
    expect(r.comparedRows).toBe(0);
    expect(r.differing).toBe(2);
    expect(() => compareCsvText('a\nbad"quote', 'different\nvalid', ',')).toThrow(OutputCompareError);
  });
  it('supports TSV, blank lines and quoted/unquoted empty fields', () => {
    expect(compareCsvText('a\tb\n\n1\t""\n', 'a\tb\r\n1\t\r\n', '\t').differing).toBe(0);
    expect(compareCsvText('a\n"x\r\ny"', 'a\n"x\ny"', ',').differing).toBe(1);
  });
  it('rejects malformed quoting, missing headers, unequal field counts and binary data', () => {
    for (const text of ['', 'a,b\n1', 'a\n"unfinished', 'a\n"ok"extra', 'a\nmid"quote', 'a\n\0']) {
      expect(() => parseCsv(text, ',')).toThrow(OutputCompareError);
    }
  });
  it('matches reordered records by an exact unique key and reports missing keys', () => {
    const r = compareCsvText('id,value\n東京,old\n大阪,same\n京都,gone', 'id,value\n大阪,same\n東京,new\n札幌,added', ',', 'id');
    expect(r.comparedRows).toBe(2);
    expect(r.differences).toEqual([
      {kind:'field',row:1,column:2,name:'value',before:'old',after:'new',key:'東京'},
      {kind:'missing-after',row:3,column:null,name:null,before:'',after:null,key:'京都'},
      {kind:'missing-before',row:3,column:null,name:null,before:null,after:'',key:'札幌'},
    ]);
    expect(compareCsvText('id,v\n1,a\n2,b', 'id,v\n2,b\n1,a', ',', 'id').differing).toBe(0);
    expect(compareCsvText('id\nA', 'id\na', ',', 'id').differing).toBe(2);
    expect(compareCsvText('id,v\n__proto__,x', 'id,v\n__proto__,x', ',', 'id').differing).toBe(0);
  });
  it('rejects missing or ambiguous key columns, duplicate keys and empty keys in either file', () => {
    const check = (a: string, b: string, key: string, code: string) => {
      try { compareCsvText(a, b, ',', key); throw new Error('expected failure'); }
      catch (e) { expect(e).toBeInstanceOf(OutputCompareError); expect((e as OutputCompareError).code).toBe(code); }
    };
    check('id,v\n1,a', 'id,v\n1,a', 'missing', 'csvKeyColumn');
    check('id,id\n1,2', 'id,id\n1,2', 'id', 'csvKeyColumn');
    check('id,v\n1,a\n1,b', 'id,v\n1,a', 'id', 'csvDuplicateKey');
    check('id,v\n1,a', 'id,v\n1,a\n1,b', 'id', 'csvDuplicateKey');
    check('id,v\n,a', 'id,v\n1,a', 'id', 'csvEmptyKey');
    check('id,v\n1,a', 'id,v\n,a', 'id', 'csvEmptyKey');
    const many = Array.from({length: 205}, (_, i) => `${i},x`).join('\n');
    check(`id,v\n${many}`, `id,v\n${many}\n0,y`, 'id', 'csvDuplicateKey');
  });
  it('bounds details and field allocation', () => {
    const count = MAX_SHOWN_DIFFERENCES + 3;
    const r = compareCsvText('a\n' + 'x\n'.repeat(count), 'a\n' + 'y\n'.repeat(count), ',');
    expect(r.differing).toBe(count);
    expect(r.differences).toHaveLength(MAX_SHOWN_DIFFERENCES);
    expect(() => parseCsv(','.repeat(MAX_CSV_FIELDS), ',')).toThrow(OutputCompareError);
  });
});
