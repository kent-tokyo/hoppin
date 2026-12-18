// Sorting and filtering the rows shown in preview tables.
//
// Only the rows already on screen are sorted; the file itself is untouched.
// Numbers compare as numbers (thousands separators, full-width digits and a
// leading currency sign are allowed), everything else with the UI language's
// collation and numeric runs compared by value ("行2" < "行10"). Empty cells
// go last in both directions.

export type SortDir = 'asc' | 'desc';
export type SortState = { col: number; dir: SortDir } | null;

/** none → ascending → descending → none. */
export function nextSort(state: SortState, col: number): SortState {
  if (!state || state.col !== col) return { col, dir: 'asc' };
  if (state.dir === 'asc') return { col, dir: 'desc' };
  return null;
}

const FULL_WIDTH = /[０-９．，－＋]/g;

/** The value of a cell that reads as a number, or null. */
export function numberOf(text: string): number | null {
  let s = text.trim().replace(FULL_WIDTH, (c) => String.fromCharCode(c.charCodeAt(0) - 0xfee0));
  s = s.replace(/^[¥￥$€£₩]/, '').replace(/[,\s_]/g, '');
  if (!/^[+-]?(\d+\.?\d*|\.\d+)([eE][+-]?\d+)?$/.test(s)) return null;
  return Number(s);
}

/**
 * The rows in the order `state` asks for, as a new array (stable: rows that
 * compare equal keep their order). `cell` reads the text of a column.
 */
export function sortRows<T>(
  rows: readonly T[],
  state: SortState,
  cell: (row: T, col: number) => string,
  lang?: string,
): T[] {
  if (!state) return [...rows];
  const { col, dir } = state;
  const sign = dir === 'asc' ? 1 : -1;
  const collator = new Intl.Collator(lang, { numeric: true, sensitivity: 'base' });
  const keyed = rows.map((row, i) => {
    const text = cell(row, col) ?? '';
    return { row, i, text, num: numberOf(text), empty: text.trim() === '' };
  });
  keyed.sort((a, b) => {
    if (a.empty || b.empty) return a.empty === b.empty ? a.i - b.i : a.empty ? 1 : -1;
    let c = 0;
    if (a.num !== null && b.num !== null) c = a.num - b.num;
    else if (a.num !== null) c = -1;
    else if (b.num !== null) c = 1;
    else c = collator.compare(a.text, b.text);
    return c !== 0 ? c * sign : a.i - b.i;
  });
  return keyed.map((k) => k.row);
}

/** The `aria-sort` value of a column header. */
export function ariaSort(state: SortState, col: number): 'ascending' | 'descending' | 'none' {
  if (!state || state.col !== col) return 'none';
  return state.dir === 'asc' ? 'ascending' : 'descending';
}

/** Full-width / half-width and case folded, so ｶﾞｲﾄﾞ finds ガイド and ＡＢＣ finds abc. */
function fold(text: string): string {
  return text.normalize('NFKC').toLocaleLowerCase();
}

/**
 * Whether a cell passes a column filter.
 *
 * - `>1000`, `>=1000`, `<0`, `<=5`: numeric comparison (cells that are not
 *   numbers fail)
 * - `=text`: the whole cell equals the text; a lone `=` finds empty cells
 * - `!text`: the cell does not contain the text
 * - anything else: the cell contains the text
 *
 * Matching ignores case and full-width / half-width differences.
 */
export function matches(text: string, query: string): boolean {
  const q = query.trim();
  if (q === '') return true;
  const cmp = /^(>=|<=|>|<|＞＝|＜＝|＞|＜|≥|≤)\s*(.+)$/.exec(q);
  if (cmp) {
    const want = numberOf(cmp[2]);
    const op = cmp[1].normalize('NFKC').replace('≥', '>=').replace('≤', '<=');
    if (want !== null) {
      const have = numberOf(text);
      if (have === null) return false;
      if (op === '>') return have > want;
      if (op === '>=') return have >= want;
      if (op === '<') return have < want;
      return have <= want;
    }
  }
  const t = fold(text.trim());
  if (q[0] === '=' || q[0] === '＝') return t === fold(q.slice(1).trim());
  if (q[0] === '!' || q[0] === '！') {
    const rest = fold(q.slice(1).trim());
    return rest === '' ? t !== '' : !t.includes(rest);
  }
  return t.includes(fold(q));
}

/** The rows whose cells pass every non-empty filter (index = column). */
export function filterRows<T>(rows: readonly T[], filters: readonly string[], cell: (row: T, col: number) => string): T[] {
  const active = filters.map((q, col) => ({ q, col })).filter((f) => f.q.trim() !== '');
  if (!active.length) return [...rows];
  return rows.filter((row) => active.every((f) => matches(cell(row, f.col) ?? '', f.q)));
}
