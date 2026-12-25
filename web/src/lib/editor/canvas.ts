// Editing several steps at once: copying, pasting and putting a step into a hop.

import { freeName, renameStep, type Pipeline, type Step, type Hop, type SettingNote } from '../pipeline';

export interface Clip {
  kind: Pipeline['kind'];
  steps: Step[];
  /** Hops between the copied steps. */
  hops: Hop[];
  layout: Pipeline['layout'];
  setting_notes: SettingNote[];
}

export function copySteps(p: Pipeline, names: string[], layout: Pipeline['layout']): Clip | null {
  const wanted = new Set(names);
  const steps = p.steps.filter((s) => wanted.has(s.name));
  if (!steps.length) return null;
  return structuredClone({
    kind: p.kind,
    steps,
    hops: p.hops.filter((h) => wanted.has(h.from) && wanted.has(h.to)),
    layout: Object.fromEntries(steps.map((s) => [s.name, layout[s.name] ?? [48, 48]])),
    setting_notes: (p.setting_notes ?? []).filter((n) => wanted.has(n.step)),
  });
}

/**
 * Adds the copied steps under new names, moved by `offset`. Settings that name
 * another copied step (join, lookup, switch) follow the new names.
 */
export function pasteSteps(p: Pipeline, clip: Clip, offset: number): { pipeline: Pipeline; names: string[] } {
  // Two passes, so that a new name never collides with a copied one.
  let part: Pipeline = { ...p, ...structuredClone(clip), parameters: [] };
  const old = clip.steps.map((s) => s.name);
  old.forEach((name, i) => (part = renameStep(part, name, `\u0001${i}`)));
  const taken: Pipeline = { ...p, steps: [...p.steps] };
  const names = old.map((name) => {
    const next = freeName(taken, name);
    taken.steps.push({ name: next, type: '', fields: [] });
    return next;
  });
  names.forEach((name, i) => (part = renameStep(part, `\u0001${i}`, name)));
  const layout = Object.fromEntries(
    Object.entries(part.layout).map(([name, [x, y]]) => [name, [x + offset, y + offset] as [number, number]]),
  );
  return {
    names,
    pipeline: {
      ...p,
      steps: [...p.steps, ...part.steps],
      hops: [...p.hops, ...part.hops],
      layout: { ...p.layout, ...layout },
      setting_notes: [...(p.setting_notes ?? []), ...(part.setting_notes ?? [])],
    },
  };
}

/**
 * Puts the step `name` (not yet connected) into hop `index`. A later step that
 * named the hop's source now names the new step.
 */
export function insertOnHop(p: Pipeline, index: number, name: string): Pipeline {
  const hop = p.hops[index];
  if (!hop) return p;
  const next = p.steps.find((s) => s.name === hop.to);
  const first = p.kind === 'workflow' ? 'success' : 'rows';
  let steps = p.steps;
  if (next) {
    const renamed = renameStep({ ...p, steps: [next], hops: [], layout: {}, setting_notes: [] }, hop.from, name).steps[0];
    // Renaming a step also renames itself: only its references may change.
    if (next.name !== hop.from) steps = p.steps.map((s) => (s === next ? renamed : s));
  }
  const hops = [...p.hops];
  hops.splice(index, 1, { from: hop.from, to: name, when: hop.when }, { from: name, to: hop.to, when: first });
  return { ...p, steps, hops };
}
