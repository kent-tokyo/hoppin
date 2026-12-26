// The sort and group-by settings as rows to choose from. A value the rows
// cannot express reads as null and is left as typed.
import { listToml, stringList, stringTable, tableToml } from './pipeline';

export interface SortRow { column: string; desc: boolean; ignoreCase: boolean }

/** As `sort_key` in crates/hoppin-engine/src/blocking/sort.rs reads one. */
export function parseSortKey(s: string): SortRow {
  let text = s.trim();
  const row: SortRow = { column: '', desc: false, ignoreCase: false };
  for (let m; (m = /^(.*)\s+(\S+)$/.exec(text)); text = m[1].trimEnd()) {
    const word = m[2].toLowerCase();
    if (word === 'desc' || word === 'descending') row.desc = true;
    else if (word === 'ignore-case') row.ignoreCase = true;
    else if (word !== 'asc' && word !== 'ascending') break;
  }
  row.column = text;
  return row;
}

export const formatSortKey = (r: SortRow) =>
  `${r.column}${r.desc ? ' desc' : ''}${r.ignoreCase ? ' ignore-case' : ''}`;

export function parseSort(value: string): SortRow[] | null {
  const list = stringList(value);
  return list && list.map(parseSortKey);
}

export const formatSort = (rows: SortRow[]) => listToml(rows.filter((r) => r.column).map(formatSortKey));

export const AGGREGATES = ['sum', 'count', 'count_values', 'count_distinct', 'avg', 'min', 'max', 'first', 'last', 'median', 'concat'] as const;
export type AggregateFn = (typeof AGGREGATES)[number];
/** `count` counts rows and takes no column; `count_values` is `count(column)`. */
export const needsColumn = (fn: AggregateFn) => fn !== 'count';

export interface AggregateRow { name: string; fn: AggregateFn; column: string }

export function parseAggregate(name: string, source: string): AggregateRow | null {
  const m = /^\s*([A-Za-z_]+)\s*\(\s*(.*?)\s*\)\s*$/s.exec(source);
  if (!m) return null;
  const fn = m[1].toLowerCase() === 'average' ? 'avg' : m[1].toLowerCase();
  let column = m[2];
  if (column.startsWith('`')) {
    const q = /^`((?:[^`]|``)*)`$/.exec(column);
    if (!q) return null;
    column = q[1].replaceAll('``', '`');
  } else if (column === '*') column = '';
  else if (/[,()'"]/.test(column)) return null;
  if (fn === 'count') return { name, fn: column ? 'count_values' : 'count', column };
  if (fn === 'count_values' || !(AGGREGATES as readonly string[]).includes(fn) || !column) return null;
  return { name, fn: fn as AggregateFn, column };
}

export function formatAggregate(r: AggregateRow): string {
  if (r.fn === 'count') return 'count()';
  const column = /[,()'"`]/.test(r.column) || r.column === '*' || r.column !== r.column.trim()
    ? `\`${r.column.replaceAll('`', '``')}\``
    : r.column;
  return `${r.fn === 'count_values' ? 'count' : r.fn}(${column})`;
}

export function parseGroupBy(group: string, aggregates: string): { group: string[]; aggregates: AggregateRow[] } | null {
  const g = stringList(group);
  const a = stringTable(aggregates);
  if (!g || !a) return null;
  const rows = a.map(([name, source]) => parseAggregate(name, source));
  return rows.every((r) => r !== null) ? { group: g, aggregates: rows as AggregateRow[] } : null;
}

export const formatAggregates = (rows: AggregateRow[]) =>
  tableToml(rows.filter(completeAggregate).map((r) => [r.name, formatAggregate(r)]));
export const completeAggregate = (r: AggregateRow) => r.name !== '' && (!needsColumn(r.fn) || r.column !== '');

/** A column name for a new aggregate, not already taken. */
export function aggregateName(fn: AggregateFn, column: string, taken: string[]): string {
  const base = fn === 'count' ? 'count' : `${column}_${fn === 'count_values' ? 'count' : fn}`;
  let name = base;
  for (let i = 2; taken.includes(name); i++) name = `${base}_${i}`;
  return name;
}
