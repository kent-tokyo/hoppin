import { MAX_OUTPUT_LINES, MAX_SHOWN_DIFFERENCES, OutputCompareError, readOutputFiles } from './outputCompare';

// The byte cap is enforced before decoding. This also bounds the number of
// array entries a delimiter-heavy file can allocate.
export const MAX_CSV_FIELDS = 100_000;
export type CsvDifference = { kind: 'header' | 'field' | 'missing-before' | 'missing-after'; row: number | null; column: number | null; name: string | null; before: string | null; after: string | null };
export type CsvComparison = { headersMatch: boolean; comparedRows: number; differing: number; differences: CsvDifference[] };

type State = 'start' | 'unquoted' | 'quoted' | 'after-quote';

/** Strict quoted-field parsing; blank physical lines outside quoted fields are ignored. */
export function parseCsv(text: string, delimiter: ',' | '\t'): string[][] {
  if (text.includes('\0')) throw new OutputCompareError('binary');
  if (text.startsWith('\uFEFF')) text = text.slice(1);
  const rows: string[][] = [];
  let row: string[] = [];
  let field = '';
  let state: State = 'start';
  let touched = false;
  let totalFields = 0;
  function pushField() {
    if (++totalFields > MAX_CSV_FIELDS) throw new OutputCompareError('csvLimit');
    row.push(field); field = ''; state = 'start';
  }
  function pushRow() {
    if (!touched && row.length === 0 && state === 'start') return;
    pushField();
    if (rows.length >= MAX_OUTPUT_LINES) throw new OutputCompareError('csvLimit');
    if (rows.length && row.length !== rows[0].length) throw new OutputCompareError('csvWidth');
    rows.push(row); row = []; touched = false;
  }
  for (let i = 0; i < text.length; i++) {
    const c = text[i];
    if (state === 'quoted') {
      if (c === '"') {
        if (text[i + 1] === '"') { field += '"'; i++; }
        else state = 'after-quote';
      } else field += c;
      continue;
    }
    if (c === delimiter) { pushField(); touched = true; continue; }
    if (c === '\n' || c === '\r') {
      if (c === '\r' && text[i + 1] === '\n') i++;
      pushRow(); continue;
    }
    if (state === 'after-quote') throw new OutputCompareError('csvSyntax');
    if (c === '"') {
      if (state !== 'start') throw new OutputCompareError('csvSyntax');
      state = 'quoted'; touched = true;
    } else {
      field += c; state = 'unquoted'; touched = true;
    }
  }
  if (state === 'quoted') throw new OutputCompareError('csvSyntax');
  pushRow();
  if (!rows.length) throw new OutputCompareError('csvHeader');
  return rows;
}

/** Compare headers first, then records and fields in their original order. */
export function compareCsvText(before: string, after: string, delimiter: ',' | '\t'): CsvComparison {
  const left = parseCsv(before, delimiter);
  const right = parseCsv(after, delimiter);
  const result: CsvComparison = {headersMatch: true, comparedRows: 0, differing: 0, differences: []};
  function add(d: CsvDifference) {
    result.differing++;
    if (result.differences.length < MAX_SHOWN_DIFFERENCES) result.differences.push(d);
  }
  const a = left[0], b = right[0];
  for (let col = 0; col < Math.max(a.length, b.length); col++) {
    if (a[col] !== b[col]) {
      result.headersMatch = false;
      add({kind:'header', row:null, column:col + 1, name:null, before:a[col] ?? null, after:b[col] ?? null});
    }
  }
  if (!result.headersMatch) return result;
  for (let i = 1; i < Math.max(left.length, right.length); i++) {
    if (!left[i] || !right[i]) {
      add({kind:left[i] ? 'missing-after' : 'missing-before', row:i, column:null, name:null, before:left[i] ? '' : null, after:right[i] ? '' : null});
      continue;
    }
    result.comparedRows++;
    for (let col = 0; col < a.length; col++) {
      if (left[i][col] !== right[i][col]) add({kind:'field', row:i, column:col + 1, name:a[col], before:left[i][col], after:right[i][col]});
    }
  }
  return result;
}

export async function compareCsvFiles(before: File, after: File, delimiter: ',' | '\t'): Promise<CsvComparison> {
  const [a, b] = await readOutputFiles(before, after);
  return compareCsvText(a, b, delimiter);
}
