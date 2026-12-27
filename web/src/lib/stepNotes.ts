// Things about a step's settings that are easy to miss and change results.
import type { Step } from './pipeline';

const value = (s: Step, key: string) => s.fields.find((f) => f.key === key)?.value.trim() ?? '';

/** Message keys to show above the settings of `step`. */
export function stepNotes(step: Step): string[] {
  const notes: string[] = [];
  // `float` holds amounts inexactly; `decimal` (Hop's BigNumber) does not.
  if (step.fields.some((f) => (f.key === 'columns' || f.key === 'fields') && /=\s*(["'])(float|double)\1/i.test(f.value))) notes.push('pe.note.float');
  // A run that found too few rows is what the next run is compared with.
  if (step.type === 'check-table' && value(step, 'max-decrease') && !value(step, 'min-rows')) {
    notes.push('pe.note.checkDecrease');
  }
  return notes;
}
