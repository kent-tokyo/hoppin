// A step that names a column that is not there: what is wrong, and renaming it.

export interface MissingColumn {
  name: string;
  /** The column the engine thinks was meant. */
  meant: string | null;
  columns: string[];
}

/** Reads the engine's "no column `x` (did you mean `y`? columns: a, b)". */
export function parseMissingColumn(message: string): MissingColumn | null {
  const m = /no column `([^`]+)` \((?:did you mean `([^`]+)`\? )?columns: (.*)\)/.exec(message);
  if (!m) return null;
  return { name: m[1], meant: m[2] ?? null, columns: m[3] ? m[3].split(', ') : [] };
}

/** Settings that are not about columns: a file called like one stays. */
const NOT_COLUMNS = new Set(['file', 'files', 'folder', 'path', 'url', 'table', 'note']);

/**
 * Renames the column in a setting's TOML text. Only whole names are replaced,
 * and text in single quotes inside an expression is a value, so it stays.
 */
function renameIn(value: string, from: string, to: string): string {
  const whole = new RegExp(`(?<![\\p{L}\\p{N}_])${from.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')}(?![\\p{L}\\p{N}_])`, 'gu');
  // A TOML literal string ('a') holding the name alone is the name itself.
  // In a list, 'a' is how TOML writes a name; in a "..." string it is a value.
  const list = value.trimStart().startsWith('[');
  return value
    .split(/('(?:[^']|'')*')/)
    .map((part, i) => (i % 2 && !(list && part === `'${from}'`) ? part : part.replace(whole, () => to)))
    .join('');
}

/** The step's settings with the column renamed, or null when none names it. */
export function renameColumn(
  fields: { key: string; value: string }[],
  from: string,
  to: string,
): { key: string; value: string }[] | null {
  let changed = false;
  const out = fields.map((f) => {
    if (NOT_COLUMNS.has(f.key)) return f;
    // `condition = '店舗 = 1'`: the outer quotes are TOML's, not a value.
    const literal = f.value.length > 1 && f.value.startsWith("'") && f.value.endsWith("'") && f.value.slice(1, -1) !== from;
    const value = literal ? `'${renameIn(f.value.slice(1, -1), from, to)}'` : renameIn(f.value, from, to);
    changed ||= value !== f.value;
    return { ...f, value };
  });
  return changed ? out : null;
}
