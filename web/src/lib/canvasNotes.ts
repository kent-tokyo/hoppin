import type { CanvasNote } from './pipeline';

/** Styles from the imported Hop XML tree. Other settings remain in hop_source. */
export interface NoteStyle {
  background?: string;
  border?: string;
  foreground?: string;
  fontFamily?: string;
  fontSize?: string;
  fontWeight?: string;
  fontStyle?: string;
  shadow?: string;
}

export function hopNoteStyle(note: CanvasNote): NoteStyle {
  if (!note.hop_source) return {};
  let root: unknown;
  try {
    root = JSON.parse(note.hop_source);
  } catch {
    return {};
  }
  if (!root || typeof root !== 'object' || !('children' in root) || !Array.isArray(root.children)) return {};
  const fields = new Map<string, string>();
  for (const child of root.children) {
    if (child && typeof child === 'object' && typeof child.name === 'string' && typeof child.text === 'string' && !fields.has(child.name)) {
      fields.set(child.name, child.text.trim());
    }
  }
  const color = (prefix: string): string | undefined => {
    const parts = ['red', 'green', 'blue'].map((c) => fields.get(prefix + c));
    if (!parts.every((part) => part !== undefined && /^\d{1,3}$/.test(part) && Number(part) <= 255)) return undefined;
    return `rgb(${parts.map(Number).join(', ')})`;
  };
  const name = fields.get('fontname');
  const size = fields.get('fontsize');
  const pointSize = size && /^\d{1,3}$/.test(size) ? Number(size) : 0;
  const flag = (key: string, yes: string, no: string) => {
    const value = fields.get(key)?.toUpperCase();
    return value === 'Y' ? yes : value === 'N' ? no : undefined;
  };
  return {
    background: color('backgroundcolor'),
    border: color('bordercolor'),
    foreground: color('fontcolor'),
    fontFamily: name && name.length <= 200 && !/[\u0000-\u001f\u007f]/.test(name) ? `${JSON.stringify(name)}, sans-serif` : undefined,
    fontSize: pointSize >= 1 && pointSize <= 200 ? `${pointSize}pt` : undefined,
    fontWeight: flag('fontbold', 'bold', 'normal'),
    fontStyle: flag('fontitalic', 'italic', 'normal'),
    shadow: flag('drawshadow', '3px 3px 6px rgb(0 0 0 / 0.3)', 'none'),
  };
}
