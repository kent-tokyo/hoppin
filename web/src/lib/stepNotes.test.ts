import { describe, expect, it } from 'vitest';
import { importNotes, scriptLine, stepNotes, unconverted } from './stepNotes';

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

describe('what an import says about a step', () => {
  it('finds the remarks of one step and why it was not converted', () => {
    const notes = ['sort: a', 'sort (Kind): not converted: x', 'sort (2): b', 'sorted: c'];
    expect(importNotes(notes, 'sort')).toEqual(['sort: a', 'sort (Kind): not converted: x']);
    expect(unconverted(step('todo', { note: '"UNCONVERTED: no such step"' }))).toBe('no such step');
    expect(unconverted(step('filter', {}))).toBeNull();
  });
  it('shows the line of a script an error names', () => {
    const js = step('javascript', { script: '"var a = 1;\\nnoSuch();"' });
    expect(scriptLine(js, 'JavaScript: noSuch is not defined (line 2)')).toEqual({ line: 2, text: 'noSuch();' });
    const long = step('javascript', { script: '"""\nvar a = 1;\nb();"""' });
    expect(scriptLine(long, 'row 3: JavaScript: x (line 2)')).toEqual({ line: 2, text: 'b();' });
    expect(scriptLine(js, 'JavaScript start script: x (line 1)')).toBeNull();
  });
});
