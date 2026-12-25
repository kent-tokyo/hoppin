// "Make a pipeline" from a file that was checked: the editor opens with an
// input step that reads it the way the check did.

import { emptyPipeline, freeName, tomlString } from './pipeline';

const KEY = 'hoppin.pipeline';

/** Returns false when the user keeps the pipeline already in the editor. */
export function startPipeline(
  type: 'csv-input' | 'excel-input',
  stepName: string,
  settings: Record<string, string | number | boolean | null | undefined>,
  confirmReplace: () => boolean,
): boolean {
  try {
    const saved = JSON.parse(localStorage.getItem(KEY) ?? 'null');
    if (saved?.steps?.length && !confirmReplace()) return false;
  } catch {
    // A damaged copy is replaced.
  }
  const p = emptyPipeline();
  const fields = Object.entries(settings)
    .filter(([, v]) => v !== null && v !== undefined && v !== '')
    .map(([key, v]) => ({ key, value: typeof v === 'string' ? tomlString(v) : String(v) }));
  const name = freeName(p, stepName);
  p.steps = [{ name, type, fields }];
  p.layout = { [name]: [48, 48] };
  localStorage.setItem(KEY, JSON.stringify(p));
  location.hash = '#pipeline';
  return true;
}
