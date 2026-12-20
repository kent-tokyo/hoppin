/** Conservative rename suggestions from user-provided target names. */
export type ColumnPair = [string, string];
export interface Suggestions { pairs: ColumnPair[]; added: number }

const normalize = (name: string) => name.normalize('NFKC').toLowerCase();
const safeName = (name: string) => name.length > 0 && name === name.trim();

/** Preserve every existing mapping, and only add a match when both names are
 * unique after case/width normalization and the exact target is not already
 * produced by another input or mapping. Values are not trimmed or rewritten. */
export function suggestColumnNames(sources: string[], targetText: string, existing: ColumnPair[]): Suggestions {
  const pairs: ColumnPair[] = existing.map(([a, b]) => [a, b]);
  const explicit = new Map(existing);
  if (explicit.size !== existing.length) return {pairs, added: 0};
  const targets = targetText.split('\n').map(x => x.endsWith('\r') ? x.slice(0, -1) : x).filter(safeName);
  const count = (names: string[]) => {
    const counts = new Map<string, number>();
    for (const name of names) counts.set(name, (counts.get(name) ?? 0) + 1);
    return counts;
  };
  const sourceNorm = count(sources.map(normalize));
  const targetNorm = count(targets.map(normalize));
  const targetByNorm = new Map(targets.map(name => [normalize(name), name]));
  const produced = count(sources.map(name => explicit.get(name) ?? name));
  const sourceSet = new Set(sources);
  for (const [name, to] of existing) {
    if (!sourceSet.has(name)) produced.set(to, (produced.get(to) ?? 0) + 1);
  }
  const normalizedOutputs = new Map<string, number>();
  for (const [name, n] of produced) {
    const key = normalize(name);
    normalizedOutputs.set(key, (normalizedOutputs.get(key) ?? 0) + n);
  }
  let added = 0;
  for (const source of sources) {
    if (!safeName(source) || explicit.has(source)) continue;
    const norm = normalize(source);
    if (sourceNorm.get(norm) !== 1 || targetNorm.get(norm) !== 1 || (normalizedOutputs.get(norm) ?? 0) > 1) continue;
    const target = targetByNorm.get(norm)!;
    if (target === source || (produced.get(target) ?? 0) > 0) continue;
    pairs.push([source, target]);
    produced.set(source, (produced.get(source) ?? 1) - 1);
    produced.set(target, (produced.get(target) ?? 0) + 1);
    added++;
  }
  return {pairs, added};
}
