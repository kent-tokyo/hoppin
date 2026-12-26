import { describe, expect, it } from 'vitest';
import { columnText, formatCondition, parseCondition, typedLiteral } from './condition';

const round = (s: string) => formatCondition(parseCondition(s)!);

describe('filter condition', () => {
  it('reads rows and writes them back', () => {
    expect(parseCondition('金額 >= 0 and 区分 in ("A", "B")')).toEqual({
      match: 'all',
      rows: [
        { column: '金額', op: '>=', values: [{ text: '0', quoted: false }] },
        { column: '区分', op: 'in', values: [{ text: 'A', quoted: true }, { text: 'B', quoted: true }] },
      ],
    });
    expect(round('金額 >= -5 or `売上 日` starts with "2026-11"')).toBe("金額 >= -5 or `売上 日` starts with '2026-11'");
    expect(round("備考 IS NOT NULL")).toBe('備考 is not null');
    expect(round("a not contains 'it''s'")).toBe("a not contains 'it''s'");
    expect(round('a <> 1')).toBe('a != 1');
  });

  it('leaves what the rows cannot show as text', () => {
    for (const s of [
      '(a = 1 or b = 2) and c = 3',
      'a = 1 and b = 2 or c = 3',
      'a = b',
      'round(a) > 1',
      'a + 1 > 2',
      'not a = 1',
      'a = "x',
      'true',
    ]) expect(parseCondition(s), s).toBeNull();
  });

  it('quotes columns and values as the engine needs', () => {
    expect(columnText('数量/箱')).toBe('`数量/箱`');
    expect(columnText('in')).toBe('`in`');
    expect(columnText('売上明細')).toBe('売上明細');
    expect(typedLiteral('100', '>', 'Text')).toEqual({ text: '100', quoted: false });
    expect(typedLiteral('100', '=', 'Text')).toEqual({ text: '100', quoted: true });
    expect(typedLiteral('100', '=', 'Integer')).toEqual({ text: '100', quoted: false });
    expect(typedLiteral('007', '=', '')).toEqual({ text: '007', quoted: true });
    expect(typedLiteral('100', 'contains', 'Integer')).toEqual({ text: '100', quoted: true });
  });
});
