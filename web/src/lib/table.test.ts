import { describe, expect, it } from 'vitest';
import { filterRows, matches, nextSort, numberOf, sortRows } from './table';

const col = (r: string[], c: number) => r[c];

describe('sortRows', () => {
  it('compares numbers by value, not as text', () => {
    const rows = [['1500'], ['320'], ['1,000'], ['-5'], ['９８０']];
    expect(sortRows(rows, { col: 0, dir: 'asc' }, col).map((r) => r[0])).toEqual([
      '-5', '320', '９８０', '1,000', '1500',
    ]);
    expect(sortRows(rows, { col: 0, dir: 'desc' }, col).map((r) => r[0])).toEqual([
      '1500', '1,000', '９８０', '320', '-5',
    ]);
  });

  it('keeps empty cells last in both directions', () => {
    const rows = [[''], ['b'], ['a'], [' ']];
    expect(sortRows(rows, { col: 0, dir: 'asc' }, col).map((r) => r[0])).toEqual(['a', 'b', '', ' ']);
    expect(sortRows(rows, { col: 0, dir: 'desc' }, col).map((r) => r[0])).toEqual(['b', 'a', '', ' ']);
  });

  it('compares numeric runs inside text by value and is stable', () => {
    const rows = [['A-10', '1'], ['A-2', '2'], ['A-2', '3']];
    expect(sortRows(rows, { col: 0, dir: 'asc' }, col).map((r) => r[1])).toEqual(['2', '3', '1']);
  });

  it('returns the original order without a sort', () => {
    const rows = [['b'], ['a']];
    const out = sortRows(rows, null, col);
    expect(out).toEqual(rows);
    expect(out).not.toBe(rows);
  });
});

describe('nextSort', () => {
  it('cycles none, ascending, descending, none', () => {
    const a = nextSort(null, 2);
    expect(a).toEqual({ col: 2, dir: 'asc' });
    const d = nextSort(a, 2);
    expect(d).toEqual({ col: 2, dir: 'desc' });
    expect(nextSort(d, 2)).toBeNull();
    expect(nextSort(d, 1)).toEqual({ col: 1, dir: 'asc' });
  });
});

describe('numberOf', () => {
  it('reads numbers with separators and currency signs', () => {
    expect(numberOf('¥1,500')).toBe(1500);
    expect(numberOf(' 3.5 ')).toBe(3.5);
    expect(numberOf('2026/11/01')).toBeNull();
    expect(numberOf('A-0001')).toBeNull();
  });
});

describe('matches', () => {
  it('finds text regardless of case and character width', () => {
    expect(matches('ｶﾞｲﾄﾞﾌﾞｯｸ（限定版）', 'ガイド')).toBe(true);
    expect(matches('ABC商事', 'abc')).toBe(true);
    expect(matches('東京本店', '大阪')).toBe(false);
    expect(matches('anything', '  ')).toBe(true);
  });

  it('compares numbers', () => {
    expect(matches('1,500', '>1000')).toBe(true);
    expect(matches('980', '>=1000')).toBe(false);
    expect(matches('-5', '<0')).toBe(true);
    expect(matches('１０', '＜＝10')).toBe(true);
    expect(matches('n/a', '>0')).toBe(false);
  });

  it('matches whole cells, empty cells and exclusions', () => {
    expect(matches('東京', '=東京')).toBe(true);
    expect(matches('東京本店', '=東京')).toBe(false);
    expect(matches('', '=')).toBe(true);
    expect(matches('x', '=')).toBe(false);
    expect(matches('札幌店', '!東京')).toBe(true);
    expect(matches('東京本店', '!東京')).toBe(false);
    expect(matches('', '!')).toBe(false);
  });
});

describe('filterRows', () => {
  it('keeps rows that pass every filter', () => {
    const rows = [['東京', '100'], ['大阪', '2000'], ['東京', '3000']];
    expect(filterRows(rows, ['東京', '>1000'], col)).toEqual([['東京', '3000']]);
    expect(filterRows(rows, ['', ''], col)).toEqual(rows);
  });
});
