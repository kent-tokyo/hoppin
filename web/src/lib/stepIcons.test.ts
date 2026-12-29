import { describe, expect, it } from 'vitest';
import definition from '../../../crates/hoppin-engine/src/definition.rs?raw';
import workflow from '../../../crates/hoppin-engine/src/workflow.rs?raw';
import { familyOf } from './stepIcons';

/** A list of names in the engine's source: `pub const NAME: &[&str] = &[ ... ];` */
function engineList(source: string, name: string): string[] {
  const body = source.match(new RegExp(`const ${name}: &\\[&str\\] = &\\[([^\\]]*)\\]`))?.[1] ?? '';
  return [...body.replace(/\/\/.*$/gm, '').matchAll(/"([^"]+)"/g)].map((m) => m[1]);
}

describe('step icons', () => {
  it.each([
    ['pipeline', definition, 'STEP_TYPES'],
    ['workflow', workflow, 'ACTION_TYPES'],
  ])('every %s type of the engine has a picture', (kind, source, list) => {
    const types = engineList(source, list);
    expect(types.length).toBeGreaterThan(30);
    expect(types.filter((ty) => !familyOf(ty, kind))).toEqual([]);
  });

  it('shows a format the same way for reading and writing', () => {
    expect(familyOf('csv-output')).toBe(familyOf('csv-input'));
    expect(familyOf('join')).toBe('merge');
    expect(familyOf('no-such-type')).toBeUndefined();
  });
});
