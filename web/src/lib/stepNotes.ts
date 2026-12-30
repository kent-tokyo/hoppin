// Things about a step's settings that are easy to miss and change results.
import { plainString, type Step } from './pipeline';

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

/** Why a step of a draft was not converted; null for any other step. */
export function unconverted(step: Step): string | null {
  if (step.type !== 'todo') return null;
  const note = plainString(value(step, 'note')) ?? '';
  return note.replace(/^UNCONVERTED: /, '');
}

/** The import's remarks about step `name`: `name: …` or `name (Type): …`. */
export function importNotes(notes: string[], name: string): string[] {
  return notes.filter((note) => {
    if (note.startsWith(`${name}: `)) return true;
    // Digits in brackets are another step of the same Hop transform.
    const rest = note.startsWith(`${name} (`) ? note.slice(name.length) : '';
    return /^ \((?!\d+\))[^()]*\): /.test(rest);
  });
}

/** The text of a TOML string, also a multi-line one. */
function text(value: string): string | null {
  const v = value.trim();
  for (const quote of ['"""', "'''"]) {
    if (v.length >= 6 && v.startsWith(quote) && v.endsWith(quote)) {
      const body = v.slice(3, -3).replace(/^\r?\n/, '');
      return quote === '"""' ? body.replace(/\\(["\\])/g, '$1') : body;
    }
  }
  return plainString(v);
}

/** The script line a JavaScript error names, with its number. */
export function scriptLine(step: Step, message: string): { line: number; text: string } | null {
  if (step.type !== 'javascript') return null;
  const found = /JavaScript(?!\s+start)[^\n]*\(line (\d+)\)/.exec(message);
  if (!found) return null;
  const line = Number(found[1]);
  const code = text(value(step, 'script'))?.split('\n')[line - 1];
  return code === undefined ? null : { line, text: code.trim() };
}
