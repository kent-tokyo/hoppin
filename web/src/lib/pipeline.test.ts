import { describe, expect, it } from 'vitest';
import { emptyPipeline, removeStep, renameCaseTargets, renameStep, type Pipeline, type Step } from './pipeline';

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
