import { describe, expect, it } from 'vitest';
import { aggregateName, formatAggregates, formatSort, parseGroupBy, parseSort } from './forms';

describe('sort and group-by forms', () => {
  it('reads sort keys the way the engine does and writes them back', () => {
    const rows = parseSort('["支店", "売上 日 DESC ignore-case", "a asc"]')!;
    expect(rows).toEqual([
      { column: '支店', desc: false, ignoreCase: false },
      { column: '売上 日', desc: true, ignoreCase: true },
      { column: 'a', desc: false, ignoreCase: false },
    ]);
    expect(formatSort(rows)).toBe('["支店", "売上 日 desc ignore-case", "a"]');
    expect(parseSort('[1]')).toBeNull();
  });

  it('reads aggregates and leaves unreadable ones alone', () => {
    const g = parseGroupBy('["支店"]', '{ "合計" = "sum(金額)", "件数" = "count()", "n" = "count(`a)b`)" }')!;
    expect(g.group).toEqual(['支店']);
    expect(g.aggregates.map((a) => a.fn)).toEqual(['sum', 'count', 'count_values']);
    expect(formatAggregates(g.aggregates)).toBe('{ "合計" = "sum(金額)", "件数" = "count()", "n" = "count(`a)b`)" }');
    for (const s of ['percentile(金額, 90)', "concat(商品, ' / ')", 'nope(a)', 'sum()'])
      expect(parseGroupBy('', `{ "x" = "${s}" }`), s).toBeNull();
  });

  it('names a new aggregate', () => {
    expect(aggregateName('sum', '金額', [])).toBe('金額_sum');
    expect(aggregateName('count', '', ['count'])).toBe('count_2');
  });
});
