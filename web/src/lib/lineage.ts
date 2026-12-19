import type { Hop, Pipeline } from './pipeline';

/** Definition-level routes, not column provenance or evidence that rows ran. */
export function lineage(p: Pipeline, selected: string): { upstream: Hop[]; downstream: Hop[] } {
  const names = new Set(p.steps.map((s) => s.name));
  if (!names.has(selected)) return { upstream: [], downstream: [] };
  const hops: Hop[] = p.hops.length ? p.hops : p.steps.slice(1).map((s, i) => ({
    from: p.steps[i].name, to: s.name, when: 'rows',
  }));
  const valid = hops.filter((h) => names.has(h.from) && names.has(h.to));
  const collect = (backward: boolean): Hop[] => {
    const seen = new Set([selected]);
    const queue = [selected];
    const found = new Set<Hop>();
    for (let i = 0; i < queue.length; i++) {
      for (const h of valid) {
        if ((backward ? h.to : h.from) !== queue[i]) continue;
        found.add(h);
        const next = backward ? h.from : h.to;
        if (!seen.has(next)) { seen.add(next); queue.push(next); }
      }
    }
    return valid.filter((h) => found.has(h));
  };
  return { upstream: collect(true), downstream: collect(false) };
}
