// The filter condition as rows of column / comparison / value, read from and
// written back to the engine's expression syntax (crates/hoppin-engine/src/expr.rs).
// An expression the rows cannot express is reported as null and left as typed.

export type ConditionOp =
  | '=' | '!=' | '<' | '<=' | '>' | '>='
  | 'contains' | 'not contains' | 'starts with' | 'not starts with' | 'ends with' | 'not ends with'
  | 'in' | 'not in' | 'is null' | 'is not null';

export const CONDITION_OPS: ConditionOp[] = [
  '=', '!=', '<', '<=', '>', '>=', 'contains', 'not contains', 'starts with', 'ends with',
  'not starts with', 'not ends with', 'in', 'not in', 'is null', 'is not null',
];

/** A value as typed, and whether it is written as quoted text. */
export interface Literal { text: string; quoted: boolean }
export interface ConditionRow { column: string; op: ConditionOp; values: Literal[] }
export interface Condition { match: 'all' | 'any'; rows: ConditionRow[] }

export const takesNoValue = (op: ConditionOp) => op === 'is null' || op === 'is not null';
export const takesList = (op: ConditionOp) => op === 'in' || op === 'not in';
const isTextOp = (op: ConditionOp) => op.includes('contains') || op.includes('with');

type Token = { kind: 'word' | 'quoted' | 'str' | 'num' | 'sym'; text: string };

const BREAK = '=<>!(),"\'`';
const KEYWORDS = new Set(['and', 'or', 'not', 'is', 'in', 'contains', 'starts', 'ends', 'with', 'when', 'then', 'else', 'end']);
const CONSTANTS = new Set(['true', 'false', 'null', 'case']);

function tokenize(s: string): Token[] | null {
  const out: Token[] = [];
  let i = 0;
  while (i < s.length) {
    const c = s[i];
    if (/\s/.test(c)) { i++; continue; }
    const two = s.slice(i, i + 2);
    if (['<=', '>=', '<>', '!=', '==', '||'].includes(two)) { out.push({ kind: 'sym', text: two }); i += 2; continue; }
    if ('=<>(),+-*/%'.includes(c)) { out.push({ kind: 'sym', text: c }); i++; continue; }
    if (c === '"' || c === "'" || c === '`') {
      let text = '';
      let closed = false;
      i++;
      while (i < s.length) {
        if (s[i] === c) {
          if (s[i + 1] === c) { text += c; i += 2; continue; }
          i++;
          closed = true;
          break;
        }
        text += s[i++];
      }
      if (!closed) return null;
      out.push({ kind: c === '`' ? 'quoted' : 'str', text });
      continue;
    }
    let word = '';
    while (i < s.length && !/\s/.test(s[i]) && !BREAK.includes(s[i])) word += s[i++];
    if (!word) return null;
    out.push({ kind: /^[0-9.]*[0-9][0-9.]*$/.test(word) ? 'num' : 'word', text: word });
  }
  return out;
}

export function parseCondition(source: string): Condition | null {
  if (!source.trim()) return { match: 'all', rows: [] };
  const toks = tokenize(source);
  if (!toks) return null;
  let pos = 0;
  const word = (w: string) => toks[pos]?.kind === 'word' && toks[pos].text.toLowerCase() === w;
  const eat = (w: string) => { if (!word(w)) return false; pos++; return true; };
  const sym = (s: string) => { if (toks[pos]?.kind !== 'sym' || toks[pos].text !== s) return false; pos++; return true; };

  function literal(): Literal | null {
    const t = toks![pos];
    if (!t) return null;
    if (t.kind === 'str') { pos++; return { text: t.text, quoted: true }; }
    if (t.kind === 'num') { pos++; return { text: t.text, quoted: false }; }
    if (t.kind === 'sym' && t.text === '-' && toks![pos + 1]?.kind === 'num') {
      pos += 2;
      return { text: `-${toks![pos - 1].text}`, quoted: false };
    }
    if (t.kind === 'word' && /^(true|false)$/i.test(t.text)) { pos++; return { text: t.text.toLowerCase(), quoted: false }; }
    return null;
  }

  function row(): ConditionRow | null {
    const t = toks![pos];
    if (!t || (t.kind !== 'word' && t.kind !== 'quoted')) return null;
    const lower = t.text.toLowerCase();
    if (t.kind === 'word' && (KEYWORDS.has(lower) || CONSTANTS.has(lower))) return null;
    pos++;
    const column = t.text;
    for (const [s, op] of [['=', '='], ['==', '='], ['!=', '!='], ['<>', '!='], ['<=', '<='], ['>=', '>='], ['<', '<'], ['>', '>']] as const) {
      if (sym(s)) {
        const v = literal();
        return v ? { column, op, values: [v] } : null;
      }
    }
    if (eat('is')) {
      const negated = eat('not');
      return eat('null') ? { column, op: negated ? 'is not null' : 'is null', values: [] } : null;
    }
    const not = eat('not') ? 'not ' : '';
    if (eat('in')) {
      if (!sym('(')) return null;
      const values: Literal[] = [];
      do {
        const v = literal();
        if (!v) return null;
        values.push(v);
      } while (sym(','));
      return sym(')') ? { column, op: `${not}in` as ConditionOp, values } : null;
    }
    let op: ConditionOp | null = null;
    if (eat('contains')) op = `${not}contains` as ConditionOp;
    else if (word('starts') || word('ends')) {
      const starts = eat('starts') || !eat('ends');
      if (!eat('with')) return null;
      op = `${not}${starts ? 'starts' : 'ends'} with` as ConditionOp;
    }
    if (!op) return null;
    const v = literal();
    return v ? { column, op, values: [v] } : null;
  }

  const rows: ConditionRow[] = [];
  let match: Condition['match'] | null = null;
  for (;;) {
    const next = row();
    if (!next) return null;
    rows.push(next);
    if (pos === toks.length) return { match: match ?? 'all', rows };
    const joiner = eat('and') ? 'all' : eat('or') ? 'any' : null;
    // Mixed `and` / `or` needs grouping the rows cannot show.
    if (!joiner || (match && joiner !== match)) return null;
    match = joiner;
  }
}

export function columnText(name: string): string {
  const lower = name.toLowerCase();
  const bare = /^[\p{L}_][\p{L}\p{M}\p{N}_]*$/u.test(name) && !KEYWORDS.has(lower) && !CONSTANTS.has(lower);
  return bare ? name : `\`${name.replaceAll('`', '``')}\``;
}

/** A plain decimal without a leading zero, so codes like `007` stay text. */
const NUMBER = /^-?(0|[1-9]\d*)(\.\d+)?$/;
const NUMERIC_TYPE = /int|decimal|number|float|double/i;
const TEXT_TYPE = /text|string|utf|char/i;

/** How a newly typed value is written for a column of `type`. */
export function typedLiteral(text: string, op: ConditionOp, type = ''): Literal {
  if (isTextOp(op)) return { text, quoted: true };
  if (/^(true|false)$/.test(text) && /bool/i.test(type)) return { text, quoted: false };
  if (!NUMBER.test(text)) return { text, quoted: true };
  // A text column compared for equality is compared as text.
  const asText = TEXT_TYPE.test(type) && !NUMERIC_TYPE.test(type) && (op === '=' || op === '!=' || takesList(op));
  return { text, quoted: asText };
}

const literalText = (v: Literal) => (v.quoted ? `'${v.text.replaceAll("'", "''")}'` : v.text);

export function formatCondition(c: Condition): string {
  return c.rows
    .map((r) => {
      const column = columnText(r.column);
      if (takesNoValue(r.op)) return `${column} ${r.op}`;
      if (takesList(r.op)) return `${column} ${r.op} (${r.values.map(literalText).join(', ')})`;
      return `${column} ${r.op} ${literalText(r.values[0] ?? { text: '', quoted: true })}`;
    })
    .join(c.match === 'all' ? ' and ' : ' or ');
}
