import { describe, expect, it } from 'vitest';
import { parseMissingColumn, renameColumn } from './columnFix';

describe('a column that is not there', () => {
  it('is read from the message, with the column that was meant', () => {
    expect(parseMissingColumn('step `東京` (filter): no column `店名` (did you mean `店舗`? columns: 店舗, 金額)')).toEqual({
      name: '店名',
      meant: '店舗',
      columns: ['店舗', '金額'],
    });
    expect(parseMissingColumn('no column `x` (columns: a)')?.meant).toBeNull();
    expect(parseMissingColumn('cannot open a.csv')).toBeNull();
  });

  it('is renamed where it is a name, not where it is a value or part of another', () => {
    const fields = [
      { key: 'condition', value: `"店名 = '店名' and 店名2 > 0"` },
      { key: 'group', value: `['店名', "店名"]` },
      { key: 'file', value: '"店名.csv"' },
    ];
    expect(renameColumn(fields, '店名', '店舗')).toEqual([
      { key: 'condition', value: `"店舗 = '店名' and 店名2 > 0"` },
      { key: 'group', value: `['店舗', "店舗"]` },
      { key: 'file', value: '"店名.csv"' },
    ]);
    expect(renameColumn(fields.slice(2), '店名', '店舗')).toBeNull();
  });

  it('reads a condition written as a TOML literal string', () => {
    expect(renameColumn([{ key: 'condition', value: `'amout > 1'` }], 'amout', 'amount')).toEqual([
      { key: 'condition', value: `'amount > 1'` },
    ]);
  });
});
