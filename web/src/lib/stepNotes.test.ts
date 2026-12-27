import { describe, expect, it } from 'vitest';
import { stepNotes } from './stepNotes';

const step = (type: string, fields: Record<string, string>) =>
  ({ name: 's', type, fields: Object.entries(fields).map(([key, value]) => ({ key, value })) });

describe('notes on a step', () => {
  it('recommends decimal where a column is read as float', () => {
    expect(stepNotes(step('cast', { columns: '{ "金額" = "float" }' }))).toEqual(['pe.note.float']);
    expect(stepNotes(step('json-input', { columns: '[{ name = "a", type = "double" }]' }))).toEqual(['pe.note.float']);
    expect(stepNotes(step('cast', { columns: '{ "金額" = "decimal(18,2)" }' }))).toEqual([]);
    expect(stepNotes(step('filter', { condition: '"kind = \'float\'"' }))).toEqual([]);
  });
  it('says that max-decrease alone does not keep warning', () => {
    expect(stepNotes(step('check-table', { 'max-decrease': '"30%"' }))).toEqual(['pe.note.checkDecrease']);
    expect(stepNotes(step('check-table', { 'max-decrease': '"30%"', 'min-rows': '100' }))).toEqual([]);
    expect(stepNotes(step('check-table', {}))).toEqual([]);
  });
});
