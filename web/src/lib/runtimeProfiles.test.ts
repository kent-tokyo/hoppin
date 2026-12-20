import { describe, expect, it } from 'vitest';
import { emptyProfiles, runtimeParameters } from './runtimeProfiles';

describe('runtimeParameters', () => {
  it('uses only active, declared nonempty values and lets them override editor secrets', () => {
    const profiles = emptyProfiles();
    profiles.development = { DB_URL: 'dev', DB_PASSWORD: 'dev-secret', OTHER: 'ignored', BLANK: '' };
    profiles.production = { DB_URL: 'prod' };
    const declared: [string, string][] = [['DB_URL', 'default'], ['DB_PASSWORD', ''], ['BLANK', 'default']];
    expect(runtimeParameters([['DB_PASSWORD', 'base'], ['TOKEN', ''] ], 'development', profiles, declared))
      .toEqual([['DB_PASSWORD', 'dev-secret'], ['DB_URL', 'dev']]);
    expect(runtimeParameters([['DB_PASSWORD', 'base']], 'production', profiles, declared))
      .toEqual([['DB_PASSWORD', 'base'], ['DB_URL', 'prod']]);
    expect(runtimeParameters([['DB_PASSWORD', 'base']], 'default', profiles, declared))
      .toEqual([['DB_PASSWORD', 'base']]);
  });
  it('does not pass a deleted or renamed parameter and returns fresh values', () => {
    const profiles = emptyProfiles();
    profiles.test = { OLD: 'value' };
    expect(runtimeParameters([], 'test', profiles, [['NEW', '']])).toEqual([]);
    expect(emptyProfiles().test).toEqual({});
  });
});
