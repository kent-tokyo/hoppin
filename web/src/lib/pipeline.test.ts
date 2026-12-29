import { describe, expect, it } from 'vitest';
import { fieldKind, columnExpression, arrange, connectionUrl, parseConnection, fold, matchesAll, shownUrl, emptyPipeline, listToml, removeStep, stringList, stringTable, tableToml, renameCaseTargets, renameStep, renameTable, type Pipeline, type Step } from './pipeline';

const step = (name: string, type: string, fields: Record<string, string> = {}): Step => ({
  name,
  type,
  fields: Object.entries(fields).map(([key, value]) => ({ key, value })),
});

const value = (p: Pipeline, step: string, key: string) =>
  p.steps.find((s) => s.name === step)?.fields.find((f) => f.key === key)?.value;

/** A pipeline whose table, file and constant are called like a step. */
function sales(): Pipeline {
  return {
    ...emptyPipeline(),
    name: '売上',
    steps: [
      step('売上', 'db-input', { url: '"${DB_URL}"', table: '"売上"' }),
      step('区分', 'constant', { columns: '{ "区分" = "売上" }' }),
      step('登録', 'db-output', { url: '"${DB_URL}"', table: '"売上"' }),
      step('控え', 'csv-output', { file: '"売上"' }),
    ],
    hops: [
      { from: '売上', to: '区分', when: 'rows' },
      { from: '区分', to: '登録', when: 'rows' },
      { from: '区分', to: '控え', when: 'rows' },
    ],
    layout: { 売上: [40, 40], 区分: [280, 40], 登録: [520, 40], 控え: [520, 160] },
  };
}

describe('renameTable', () => {
  it('follows a step in SQL and leaves the rest alone', () => {
    expect(renameTable("SELECT 売上.売上, x FROM 売上 WHERE x = '売上'", '売上', '読込 2')).toBe(
      `SELECT "読込 2".売上, x FROM "読込 2" WHERE x = '売上'`,
    );
    expect(renameTable('SELECT a FROM m, "b 1" JOIN b USING (b)', 'b 1', 'c')).toBe('SELECT a FROM m, c JOIN b USING (b)');
    expect(renameTable('SELECT a, b FROM t -- FROM b', 'b', 'c')).toBe('SELECT a, b FROM t -- FROM b');
  });
});

describe('renameStep', () => {
  it('keeps table names, files and constants that match the old name', () => {
    const p = renameStep(sales(), '売上', '売上読込');
    expect(p.steps.map((s) => s.name)).toEqual(['売上読込', '区分', '登録', '控え']);
    expect(value(p, '売上読込', 'table')).toBe('"売上"');
    expect(value(p, '登録', 'table')).toBe('"売上"');
    expect(value(p, '控え', 'file')).toBe('"売上"');
    expect(value(p, '区分', 'columns')).toBe('{ "区分" = "売上" }');
    expect(p.hops[0]).toEqual({ from: '売上読込', to: '区分', when: 'rows' });
    expect(p.layout).toEqual({ 売上読込: [40, 40], 区分: [280, 40], 登録: [520, 40], 控え: [520, 160] });
  });

  it('changes nothing but the name, hops and layout', () => {
    const before = sales();
    const after = renameStep(before, '登録', '本番登録');
    const back = renameStep(after, '本番登録', '登録');
    expect(back).toEqual(before);
    expect(after.steps.map((s) => s.fields)).toEqual(before.steps.map((s) => s.fields));
  });

  it('follows settings that name a step', () => {
    const p: Pipeline = {
      ...emptyPipeline(),
      steps: [
        step('売上', 'csv-input', { file: '"売上.csv"' }),
        step('商品', 'csv-input', { file: '"商品.csv"' }),
        step('結合', 'join', { left: '"売上"', right: '"商品"', keys: '["売上"]' }),
        step('参照', 'lookup', { from: '"商品"', keys: '["コード"]', values: '["売上"]' }),
        step('連結', 'append', { head: '"売上"', tail: "'商品'" }),
        step('差分', 'diff', { reference: '"売上"', compare: '"商品"', keys: '["コード"]' }),
        step('振分', 'switch', {
          column: '"売上"',
          cases: '{ "売上" = "売上", \'通常\' = \'商品\', "返品" = "返品処理" }',
          default: '"商品"',
        }),
      ],
      hops: [],
      layout: {},
    };
    const r = renameStep(p, '商品', '商品マスタ');
    expect(value(r, '結合', 'right')).toBe('"商品マスタ"');
    expect(value(r, '結合', 'left')).toBe('"売上"');
    expect(value(r, '参照', 'from')).toBe('"商品マスタ"');
    expect(value(r, '連結', 'tail')).toBe('"商品マスタ"');
    expect(value(r, '差分', 'compare')).toBe('"商品マスタ"');
    expect(value(r, '振分', 'default')).toBe('"商品マスタ"');
    expect(value(r, '振分', 'cases')).toBe('{ "売上" = "売上", \'通常\' = "商品マスタ", "返品" = "返品処理" }');

    const s = renameStep(p, '売上', '明細');
    // Keys, columns and case values are not step names.
    expect(value(s, '結合', 'keys')).toBe('["売上"]');
    expect(value(s, '参照', 'values')).toBe('["売上"]');
    expect(value(s, '振分', 'column')).toBe('"売上"');
    expect(value(s, '振分', 'cases')).toBe('{ "売上" = "明細", \'通常\' = \'商品\', "返品" = "返品処理" }');
    expect(value(s, '結合', 'left')).toBe('"明細"');
    expect(value(s, '連結', 'head')).toBe('"明細"');
    expect(value(s, '差分', 'reference')).toBe('"明細"');
  });

  it('leaves workflow action settings alone', () => {
    const p: Pipeline = {
      ...emptyPipeline('workflow'),
      steps: [step('集計', 'pipeline', { file: '"集計"' }), step('通知', 'log', { text: '"集計"' })],
      hops: [{ from: '集計', to: '通知', when: 'success' }],
      layout: {},
    };
    const r = renameStep(p, '集計', '月次集計');
    expect(value(r, '月次集計', 'file')).toBe('"集計"');
    expect(value(r, '通知', 'text')).toBe('"集計"');
    expect(r.hops[0].from).toBe('月次集計');
  });
});

describe('setting descriptions', () => {
  it('follows a renamed step and is removed only with that step', () => {
    const p = sales();
    p.setting_notes = [
      { step: '区分', key: 'condition', text: '条件の説明' },
      { step: '登録', key: 'table', text: '出力先' },
    ];
    const renamed = renameStep(p, '区分', '分類');
    expect(renamed.setting_notes).toEqual([
      { step: '分類', key: 'condition', text: '条件の説明' },
      { step: '登録', key: 'table', text: '出力先' },
    ]);
    expect(removeStep(renamed, '分類').setting_notes).toEqual([{ step: '登録', key: 'table', text: '出力先' }]);
    expect(p.setting_notes[0].step).toBe('区分');
  });
});

describe('renameCaseTargets', () => {
  it('handles escapes and leaves other text as written', () => {
    expect(renameCaseTargets('{"a\\"b"="x",  "c" = "x" }', 'x', 'y')).toBe('{"a\\"b"="y",  "c" = "y" }');
    expect(renameCaseTargets('{ "x" = "z" }', 'x', 'y')).toBe('{ "x" = "z" }');
    // An escaped name is still the same name.
    expect(renameCaseTargets('{ "" = "x\\u0041" }', 'xA', 'y')).toBe('{ "" = "y" }');
  });
});

describe('removeStep', () => {
  it('drops the step, its hops and its place', () => {
    const p = removeStep(sales(), '区分');
    expect(p.steps.map((s) => s.name)).toEqual(['売上', '登録', '控え']);
    expect(p.hops).toEqual([]);
    expect(Object.keys(p.layout)).toEqual(['売上', '登録', '控え']);
    expect(value(p, '登録', 'table')).toBe('"売上"');
  });
});

describe('arrange', () => {
  it('puts steps in columns by depth, in the order of what feeds them', () => {
    const p: Pipeline = {
      ...emptyPipeline(),
      steps: [
        step('A', 'csv-input'),
        step('B', 'csv-input'),
        step('出力B', 'csv-output'),
        step('出力A', 'csv-output'),
        step('結合', 'join'),
        step('結果', 'csv-output'),
      ],
      hops: [
        { from: 'A', to: '出力A', when: 'rows' },
        { from: 'B', to: '出力B', when: 'rows' },
        { from: 'A', to: '結合', when: 'rows' },
        { from: 'B', to: '結合', when: 'rows' },
        { from: '結合', to: '結果', when: 'rows' },
      ],
      layout: { A: [900, 900] },
    };
    const l = arrange(p);
    expect(Object.keys(l).sort()).toEqual(p.steps.map((s) => s.name).sort());
    expect(l['A'][0]).toBe(l['B'][0]);
    expect(l['A'][1]).toBeLessThan(l['B'][1]);
    // Column 2: 出力A (fed by row 0), then 結合 (rows 0 and 1), then 出力B (row 1).
    expect(l['出力A'][1]).toBeLessThan(l['結合'][1]);
    expect(l['結合'][1]).toBeLessThan(l['出力B'][1]);
    expect(l['結果'][0]).toBeGreaterThan(l['結合'][0]);
    expect(new Set(Object.values(l).map((v) => v.join())).size).toBe(6);
  });

  it('stops on loops', () => {
    const p: Pipeline = {
      ...emptyPipeline('workflow'),
      steps: [step('a', 'log'), step('b', 'log')],
      hops: [
        { from: 'a', to: 'b', when: 'failure' },
        { from: 'b', to: 'a', when: 'always' },
      ],
      layout: {},
    };
    expect(Object.keys(arrange(p)).sort()).toEqual(['a', 'b']);
  });
});

describe('column settings', () => {
  it('reads and writes lists and tables of strings', () => {
    expect(stringList('["店舗", \'金額\' ,"a\\"b"]')).toEqual(['店舗', '金額', 'a"b']);
    expect(stringList('')).toEqual([]);
    expect(stringList('["a" "b"]')).toBeNull();
    expect(stringList('[1, 2]')).toBeNull();
    expect(stringTable('{ "金額" = "decimal(12,2)", code = \'コード\' }')).toEqual([
      ['金額', 'decimal(12,2)'],
      ['code', 'コード'],
    ]);
    expect(stringTable('{ a = 1 }')).toBeNull();
    expect(stringTable('{ "a" = "b" "c" = "d" }')).toBeNull();
    expect(listToml(['店舗', 'a"b'])).toBe('["店舗", "a\\"b"]');
    expect(tableToml([['金額', '売上']])).toBe('{ "金額" = "売上" }');
    expect(stringTable(tableToml([['a b', 'c'], ['d', '']]))).toEqual([['a b', 'c'], ['d', '']]);
    expect(listToml([])).toBe('');
  });
});

describe('CJK text', () => {
  it('folds width, case and kana for matching', () => {
    expect(fold('ＣＳＶ　ｳﾘｱｹﾞ うりあげ')).toBe('csv ウリアゲ ウリアゲ');
    expect(matchesAll('しゅうけい csv', 'シュウケイ', 'csv-input')).toBe(true);
    expect(matchesAll('集計 excel', '集計', 'csv-input')).toBe(false);
    expect(matchesAll('', 'anything')).toBe(true);
  });

  it('shows connection URLs with their letters and takes full-width ports', () => {
    const url = connectionUrl(
      { name: 'DB', kind: 'postgres', host: 'db', port: '５４３２', database: '売上', user: '担当', file: '' },
      true,
    );
    expect(url).toBe('postgres://%E6%8B%85%E5%BD%93:${DB_PASSWORD}@db:5432/%E5%A3%B2%E4%B8%8A');
    expect(shownUrl(url)).toBe('postgres://担当:${DB_PASSWORD}@db:5432/売上');
    expect(shownUrl('%E0%A4%A')).toBe('%E0%A4%A');
  });

  it('reads and writes Snowflake connections', () => {
    for (const [url, connection] of [['snowflake://', ''], ['snowflake://PROD_1', 'PROD_1']]) {
      const c = parseConnection('DWH_URL', url);
      expect(c).toMatchObject({ kind: 'snowflake', name: 'DWH', connection });
      expect(connectionUrl(c!, true)).toBe(url);
    }
    expect(parseConnection('DWH_URL', 'snowflake://a b')).toBeNull();
  });
});


describe('columnExpression', () => {
  it('quotes names and escapes embedded backticks', () => {
    expect(columnExpression('first name')).toBe('`first name`');
    expect(columnExpression('項目`名')).toBe('`項目``名`');
  });
});


describe('child workflow wait settings', () => {
  it('edits child wait as a boolean while keeping repeat wait as a separate value', () => {
    expect(fieldKind('pipeline', 'wait')).toBe('bool');
    expect(fieldKind('workflow', 'wait')).toBe('bool');
    expect(fieldKind('repeat', 'wait')).not.toBe('bool');
    expect(fieldKind('pipeline', 'timeout-ms')).toBe('text');
    expect(fieldKind('shell', 'timeout')).toBe('text');
    expect(fieldKind('shell', 'arguments')).toBe('raw');
  });
});
describe('hierarchy and unit setting input types',()=>{
 it('keeps unit scale numeric and self inclusion boolean without changing other scale/into fields',()=>{
  expect(fieldKind('unit-convert','scale')).toBe('int');expect(fieldKind('unit-convert','into')).toBe('text');expect(fieldKind('hierarchy','max-depth')).toBe('int');expect(fieldKind('hierarchy','include-self')).toBe('bool');expect(fieldKind('split','into')).toBe('raw');expect(fieldKind('file-metrics','scale')).toBe('text');
 });
});
