// Which columns may be read without being asked: reading runs the steps up to
// that point, so only steps that read local files and compute on rows count.
// Databases, web services and commands are read from the button only.
import { plainString, type Pipeline } from './pipeline';

const FILE_INPUTS = new Set(['csv-input', 'excel-input', 'json-input', 'xml-input', 'parquet-input', 'properties-input', 'data-grid', 'fixed-width-input', 'dbf-input', 'avro-input', 'access-input', 'arrow-input', 'regex-input', 'sas-input', 'spss-input', 'stata-input', 'shapefile-input', 'geojson-input', 'geopackage-input', 'ltsv-input']);
const ROW_STEPS = new Set([
  'filter', 'select', 'remove', 'rename', 'cast', 'calc', 'sql', 'sort', 'group-by', 'group-by-all', 'join', 'lookup',
  'append', 'unique', 'unique-consecutive', 'constant', 'set-constant', 'copy-field', 'map', 'if-null', 'mask',
  'split', 'flatten', 'split-rows', 'switch', 'sequence', 'validate', 'pivot', 'unpivot', 'window', 'repeat',
  'json-explode', 'xml-explode', 'yaml-fields', 'detect-last-row', 'clone-rows',
]);

/** `step` and everything before it, or null when one of them may not be run unasked. */
export function localSignature(p: Pipeline, step: string): string | null {
  const todo = [step];
  const seen = new Set<string>();
  const parts: unknown[] = [];
  while (todo.length) {
    const name = todo.pop()!;
    if (seen.has(name)) continue;
    seen.add(name);
    const s = p.steps.find((x) => x.name === name);
    if (!s) return null;
    const from = p.hops.filter((h) => h.to === name).map((h) => h.from);
    if (from.length ? !ROW_STEPS.has(s.type) : !FILE_INPUTS.has(s.type)) return null;
    if (!from.length && s.type !== 'data-grid') {
      const file = s.fields.find((f) => f.key === 'file')?.value ?? '';
      // A remote address (http, s3, sftp, ...) is not a local file.
      if (!file || (plainString(file) ?? file).includes('://')) return null;
    }
    parts.push([s.name, s.type, s.fields.map((f) => [f.key, f.value]), from]);
    todo.push(...from);
  }
  return JSON.stringify([parts.sort(), p.parameters, p.functions, p.function_files]);
}
