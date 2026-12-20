/** Ordered line comparison for two small UTF-8 output files. */
export const MAX_OUTPUT_BYTES = 2 * 1024 * 1024;
export const MAX_OUTPUT_LINES = 100_000;
export const MAX_SHOWN_DIFFERENCES = 200;
export const MAX_LINE_DISPLAY = 500;

export type Difference = { line: number; before: string | null; after: string | null };
export type Comparison = { beforeLines: number; afterLines: number; differingLines: number; differences: Difference[] };
export type CompareError = 'size' | 'encoding' | 'binary' | 'lines';
export class OutputCompareError extends Error {
  constructor(public code: CompareError) { super(code); }
}

/** CRLF is normalized to LF; a final newline remains significant. */
export function compareOutputText(before: string, after: string): Comparison {
  if (before.includes('\0') || after.includes('\0')) throw new OutputCompareError('binary');
  const a = before.replaceAll('\r\n', '\n').split('\n');
  const b = after.replaceAll('\r\n', '\n').split('\n');
  if (a.length > MAX_OUTPUT_LINES || b.length > MAX_OUTPUT_LINES) throw new OutputCompareError('lines');
  const differences: Difference[] = [];
  let differingLines = 0;
  for (let i = 0; i < Math.max(a.length, b.length); i++) {
    if (a[i] !== b[i]) {
      differingLines++;
      if (differences.length < MAX_SHOWN_DIFFERENCES) {
        differences.push({ line: i + 1, before: a[i] ?? null, after: b[i] ?? null });
      }
    }
  }
  return {beforeLines: a.length, afterLines: b.length, differingLines, differences};
}

export async function compareOutputFiles(before: File, after: File): Promise<Comparison> {
  if (before.size > MAX_OUTPUT_BYTES || after.size > MAX_OUTPUT_BYTES) throw new OutputCompareError('size');
  const buffers = await Promise.all([before.arrayBuffer(), after.arrayBuffer()]);
  let text: string[];
  try {
    text = buffers.map(bytes => new TextDecoder('utf-8', {fatal: true}).decode(bytes));
  } catch {
    throw new OutputCompareError('encoding');
  }
  return compareOutputText(text[0], text[1]);
}
