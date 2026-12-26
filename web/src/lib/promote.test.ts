import { describe, expect, it } from 'vitest';
import { appliable, readBundle, type Planned } from './promote';

const file = (status: Planned['status'], problem: string | null = null): Planned => ({
  path: 'a.hoppin.toml',
  status,
  text: '',
  current: '',
  missing: [],
  findings: [],
  problem,
  base: '',
});

describe('promote', () => {
  it('reads only bundles', () => {
    expect(readBundle('{"format":"hoppin-bundle","version":1,"files":[]}').files).toEqual([]);
    for (const bad of ['', '{}', '[1]', 'null']) expect(() => readBundle(bad)).toThrow();
  });
  it('applies only when something changes and nothing is wrong', () => {
    expect(appliable([file('same'), file('new')])).toBe(true);
    expect(appliable([file('same')])).toBe(false);
    expect(appliable([file('new'), file('changed', 'x')])).toBe(false);
  });
});
