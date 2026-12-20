/** Change only the named visible input columns, preserving all other entries and their order. */
export function selectVisibleColumns(current: string[], visible: string[], selected: boolean): string[] {
  const targets = new Set(visible);
  if (!selected) return current.filter((name) => !targets.has(name));
  const existing = new Set(current);
  const result = [...current];
  for (const name of visible) {
    if (!existing.has(name)) {
      result.push(name);
      existing.add(name);
    }
  }
  return result;
}
