import { describe, expect, it } from 'vitest';
import { definitionDiff, MAX_DIFF_CHARS, MAX_DIFF_LINES } from './definitionDiff';

describe('definitionDiff', () => {
  it('shows edits and preserves both definitions, including repeated lines and newlines', () => {
    const before = 'name = "売上"\n[[steps]]\nname = "old"\n[[steps]]\n';
    const after = 'name = "売上"\n[[steps]]\nname = "new"\n[[steps]]\n';
    const lines = definitionDiff(before, after)!;
    expect(lines.filter(x => x.kind !== 'added').map(x => x.text).join('\n')).toBe(before);
    expect(lines.filter(x => x.kind !== 'removed').map(x => x.text).join('\n')).toBe(after);
    expect(lines).toContainEqual({ kind: 'removed', text: 'name = "old"' });
    expect(lines).toContainEqual({ kind: 'added', text: 'name = "new"' });
  });
  it('distinguishes empty content, inserts, deletions and the final newline', () => {
    expect(definitionDiff('a', 'a\n')).toEqual([{kind:'same',text:'a'}, {kind:'added',text:''}]);
    expect(definitionDiff('', 'x')!.map(x => x.kind)).toEqual(['removed', 'added']);
    expect(definitionDiff('a\nb', 'a')!.at(-1)).toEqual({kind:'removed',text:'b'});
  });
  it('bounds memory and processing for large inputs', () => {
    expect(definitionDiff('x'.repeat(MAX_DIFF_CHARS + 1), '')).toBeNull();
    expect(definitionDiff('x\n'.repeat(MAX_DIFF_LINES), '')).toBeNull();
  });
});
