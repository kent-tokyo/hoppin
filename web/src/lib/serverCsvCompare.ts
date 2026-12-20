import { OutputCompareError } from './outputCompare';
import type { CsvComparison, CsvDifference } from './csvOutputCompare';

type Detail = { kind: string; row?: number; column?: number; column_name?: string; before?: string | null; after?: string | null; key?: string[]; key_truncated?: boolean[]; before_truncated?: boolean; after_truncated?: boolean; column_name_truncated?: boolean };
type Report = { headers_match: boolean; compared_rows: number; differences: number; details: Detail[] };

/** Uploads are streamed to the server; it deletes its temporary files after use. */
export async function compareCsvOnServer(before: File, after: File, delimiter: ',' | '\t', key: string | undefined, signal?: AbortSignal): Promise<CsvComparison> {
  const query = new URLSearchParams({ delimiter: delimiter === '\t' ? 'tab' : 'comma' });
  if (key !== undefined) query.set('key', key);
  const form = new FormData();
  form.append('before', before);
  form.append('after', after);
  const response = await fetch(`/api/compare-csv?${query}`, { method: 'POST', headers: { 'x-hoppin-compare': '1' }, body: form, signal });
  const payload = await response.json();
  if (!response.ok) {
    const message = String(payload.error ?? '');
    if (message.includes('duplicate key')) throw new OutputCompareError('csvDuplicateKey');
    if (message.includes('empty key')) throw new OutputCompareError('csvEmptyKey');
    if (message.includes('key column') || message.includes('invalid key')) throw new OutputCompareError('csvKeyColumn');
    if (message.toLowerCase().includes('utf-8')) throw new OutputCompareError('encoding');
    if (message.includes('found record') && message.includes('fields')) throw new OutputCompareError('csvWidth');
    if (message.includes('header row')) throw new OutputCompareError('csvHeader');
    if (message.includes('invalid CSV quoting')) throw new OutputCompareError('csvSyntax');
    if (message.includes('binary data')) throw new OutputCompareError('binary');
    throw new Error('CSV comparison failed');
  }
  const report = payload as Report;
  const differences: CsvDifference[] = report.details.map(d => {
    const kind = d.kind === 'value' ? 'field' : d.kind === 'missing_after' ? 'missing-after' : d.kind === 'missing_before' ? 'missing-before' : 'header';
    return { kind, row: d.row ?? null, column: d.column ?? null, name: d.column_name == null ? null : d.column_name + (d.column_name_truncated ? '…' : ''),
      before: kind === 'missing-after' ? '' : d.before == null ? null : d.before + (d.before_truncated ? '…' : ''),
      after: kind === 'missing-before' ? '' : d.after == null ? null : d.after + (d.after_truncated ? '…' : ''),
      ...(d.key ? { key: d.key.map((part, i) => part + (d.key_truncated?.[i] ? '…' : '')).join(' / ') } : {}) };
  });
  return { headersMatch: report.headers_match, comparedRows: report.compared_rows, differing: report.differences, differences };
}
