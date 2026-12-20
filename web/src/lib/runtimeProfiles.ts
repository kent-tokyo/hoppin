/** In-page runtime overrides; never part of a saved pipeline definition. */
export type Profile = 'default' | 'development' | 'test' | 'production';
export type NamedProfile = Exclude<Profile, 'default'>;
export type ProfileValues = Record<NamedProfile, Record<string, string>>;
export type ParameterPairs = [string, string][];

export function emptyProfiles(): ProfileValues {
  return { development: {}, test: {}, production: {} };
}

/** Active profile wins over editor-provided secrets for declared parameter names.
 * Blank values inherit the existing server/environment/default resolution. */
export function runtimeParameters(
  secrets: ParameterPairs, profile: Profile, values: ProfileValues, declared: ParameterPairs,
): ParameterPairs {
  const result = new Map(secrets.filter(([, value]) => value !== ''));
  if (profile !== 'default') {
    const names = new Set(declared.map(([name]) => name).filter(Boolean));
    for (const [name, value] of Object.entries(values[profile])) {
      if (names.has(name) && value !== '') result.set(name, value);
    }
  }
  return [...result.entries()];
}
