// "Make a pipeline" from a file that was checked: the editor opens with an
// input step that reads it the way the check did.

import { inlineToml } from './schemaDrift';
import { emptyPipeline, freeName, tomlString } from './pipeline';

const KEY = 'hoppin.pipeline';

/** Returns false when the user keeps the pipeline already in the editor. */
export function startPipeline(
  type: 'csv-input' | 'excel-input',
  stepName: string,
  settings: Record<string, string | number | boolean | null | undefined>,
  confirmReplace: () => boolean,
  contract?: Record<string, unknown> | null,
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
  if (contract) {
    const check = freeName(p, 'Schema contract');
    p.steps.push({name:check,type:'schema-contract',fields:Object.entries(contract).map(([key,v])=>({key,value:inlineToml(v)}))});
    p.hops.push({from:name,to:check,when:'rows'});
    p.layout[check]=[320,48]; p.fail_on_rejected=true;
  }
  localStorage.setItem(KEY, JSON.stringify(p));
  location.hash = '#pipeline';
  return true;
}
