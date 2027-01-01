// Spreadsheets: types and calls for `POST /api/excel`, and A1 cell ranges.

import { post, profileParams, type ProfileOptions, type ColumnStats, type Issue } from './api';

export const EXCEL_NAME = /\.(xlsx|xlsm|xltx|xltm|xlsb|xls|ods)$/i;

export interface ExcelOptions extends ProfileOptions {
  sheet: string; // '' = the first sheet
  header: string; // '' = find automatically, 'none' or a 1-based row
  headerRows: number;
  range: string; // '' = the whole sheet
}

export const DEFAULT_EXCEL: ExcelOptions = { sheet: '', header: '', headerRows: 1, range: '' };

export interface GridRow {
  row: number;
  cells: string[];
  /** One letter per cell: n number, d date, b boolean, e error, t text, - empty. */
  kinds: string;
}

export interface ExcelPreview {
  schema?: import("./schemaDrift").InputSchema;
  profile?: import("./api").ProfileReport;
  file: string;
  bytes: number;
  format: string;
  disguised_as: string | null;
  sheets: string[];
  sheet: string;
  date1904: boolean;
  header_row: number | null;
  rows: number;
  first_row: number | null;
  last_row: number | null;
  error_cells: number;
  wide_rows: number;
  period: string | null;
  columns: ColumnStats[];
  elapsed_ms: number;
  range: string | null;
  header_rows: number;
  headers: string[];
  sample: { line: number; fields: string[] }[];
  grid: { columns: string[]; rows: GridRow[]; more_rows: boolean; more_columns: boolean };
  /** Tables found on the whole sheet. */
  tables: { range: string; rows: number; columns: number; header: string[]; possible_totals: string[] }[];
  issues: Issue[];
}

export async function inspectExcel(file: File, o: ExcelOptions, lang: string): Promise<ExcelPreview> {
  const q = new URLSearchParams({ name: file.name, lang });
  profileParams(q,o);
  if (o.sheet) q.set('sheet', o.sheet);
  if (o.header) q.set('header', o.header);
  if (o.headerRows > 1) q.set('header_rows', String(o.headerRows));
  if (o.range.trim()) q.set('range', o.range.trim());
  return post<ExcelPreview>(`/api/excel?${q}`, file);
}

/** Column letters for a 0-based column (0 → A, 27 → AB). */
export function columnName(col: number): string {
  let s = '';
  let n = col;
  for (;;) {
    s = String.fromCharCode(65 + (n % 26)) + s;
    if (n < 26) return s;
    n = Math.floor(n / 26) - 1;
  }
}

function columnIndex(letters: string): number {
  let n = 0;
  for (const ch of letters.toUpperCase()) n = n * 26 + (ch.charCodeAt(0) - 64);
  return n - 1;
}

/** A parsed range: rows 1-based, columns 0-based, open ends as Infinity. */
export interface Rect {
  r0: number;
  r1: number;
  c0: number;
  c1: number;
}

/** Parses the server's normalized range (`B3:F200`, `B3:F`, `B3:`, `A1:200`). */
export function parseRange(s: string | null): Rect | null {
  if (!s) return null;
  const m = /^([A-Z]*)(\d*):([A-Z]*)(\d*)$/.exec(s);
  if (!m) return null;
  return {
    c0: m[1] ? columnIndex(m[1]) : 0,
    r0: m[2] ? Number(m[2]) : 1,
    c1: m[3] ? columnIndex(m[3]) : Infinity,
    r1: m[4] ? Number(m[4]) : Infinity,
  };
}

/** A1 text for a rectangle; an infinite bottom gives `B3:F`. */
export function rangeText(r: Rect): string {
  const end = (Number.isFinite(r.c1) ? columnName(r.c1) : '') + (Number.isFinite(r.r1) ? String(r.r1) : '');
  return `${columnName(r.c0)}${r.r0}:${end}`;
}
