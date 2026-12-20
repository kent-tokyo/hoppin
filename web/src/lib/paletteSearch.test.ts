import { describe, expect, it } from 'vitest';
import { stepSearchLabels } from './i18n.svelte';
import { matchesAll } from './pipeline';

describe('multilingual palette search', () => {
  it('finds the same step using Japanese, English, simplified and traditional Chinese, or Korean', () => {
    const labels = stepSearchLabels('filter', 'pipeline');
    for (const query of ['絞り込み', 'filter', '筛选', '篩選', '필터']) {
      expect(matchesAll(query, 'filter', ...labels), query).toBe(true);
    }
  });
  it('combines terms from languages and normalizes case and character width', () => {
    const labels = stepSearchLabels('csv-input', 'pipeline');
    expect(matchesAll('ＣＳＶ 输入', 'csv-input', ...labels)).toBe(true);
    expect(matchesAll('csv 入力', 'csv-input', ...labels)).toBe(true);
    expect(matchesAll('csv xyz', 'csv-input', ...labels)).toBe(false);
  });
  it('uses action-specific translations rather than the identically named step', () => {
    const action = stepSearchLabels('join', 'workflow');
    const step = stepSearchLabels('join', 'pipeline');
    expect(matchesAll('分岐 待つ', 'join', ...action)).toBe(true);
    expect(matchesAll('結合', ...action)).toBe(false);
    expect(matchesAll('結合', ...step)).toBe(true);
  });
  it('falls back to internal names for unknown types', () => {
    expect(stepSearchLabels('new-plugin', 'pipeline')).toEqual(Array(5).fill('new-plugin'));
  });
});
