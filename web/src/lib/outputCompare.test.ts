import { describe, expect, it } from 'vitest';
import { compareOutputText, MAX_OUTPUT_LINES, MAX_SHOWN_DIFFERENCES, OutputCompareError } from './outputCompare';

describe('compareOutputText', () => {
  it('compares ordered lines, preserving empty values, CJK, and a final newline', () => {
    const result = compareOutputText('商品,金額\r\n東京,1\r\n', '商品,金額\n東京,2');
    expect(result.beforeLines).toBe(3);
    expect(result.afterLines).toBe(2);
    expect(result.differences).toEqual([
      {line: 2, before: '東京,1', after: '東京,2'},
      {line: 3, before: '', after: null},
    ]);
  });
  it('reports equal text, including normalized CRLF', () => {
    expect(compareOutputText('a\r\nb', 'a\nb').differingLines).toBe(0);
  });
  it('counts all differences while bounding display', () => {
    const lines = Array(MAX_SHOWN_DIFFERENCES + 5).fill('a').join('\n');
    const result = compareOutputText(lines, lines.replaceAll('a', 'b'));
    expect(result.differingLines).toBe(MAX_SHOWN_DIFFERENCES + 5);
    expect(result.differences).toHaveLength(MAX_SHOWN_DIFFERENCES);
  });
  it('rejects binary content and excessive line counts', () => {
    expect(() => compareOutputText('a\0b', 'a')).toThrow(OutputCompareError);
    expect(() => compareOutputText('x\n'.repeat(MAX_OUTPUT_LINES), '')).toThrow(OutputCompareError);
  });
});
