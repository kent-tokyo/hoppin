import { describe, expect, it } from 'vitest';
import { selectVisibleColumns } from './columnSelection';

describe('bulk column selection', () => {
  it('appends visible columns in input order without changing a manually chosen order', () => {
    const original = ['金額', 'unknown', 'id'];
    expect(selectVisibleColumns(original, ['id', '店舗', '金額', '地域'], true))
      .toEqual(['金額', 'unknown', 'id', '店舗', '地域']);
    expect(original).toEqual(['金額', 'unknown', 'id']);
  });
  it('clears only matching input columns and retains hidden and missing selections', () => {
    expect(selectVisibleColumns(['金額', 'unknown', 'id', '店舗'], ['id', '店舗'], false))
      .toEqual(['金額', 'unknown']);
    expect(selectVisibleColumns(['id'], [], false)).toEqual(['id']);
    expect(selectVisibleColumns(['id'], ['店舗', '店舗'], true)).toEqual(['id', '店舗']);
  });
});
