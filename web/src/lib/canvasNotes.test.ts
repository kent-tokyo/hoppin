import { describe, expect, it } from 'vitest';
import { hopNoteStyle } from './canvasNotes';

const note = (fields: Record<string, string>) => ({
  text: '本文',
  hop_source: JSON.stringify({ name: 'notepad', children: Object.entries(fields).map(([name, text]) => ({ name, text })) }),
});

describe('Hop note styles', () => {
  it('maps the imported colors and point font settings', () => {
    expect(hopNoteStyle(note({
      backgroundcolorred: '15', backgroundcolorgreen: '136', backgroundcolorblue: '210',
      bordercolorred: '200', bordercolorgreen: '231', bordercolorblue: '250',
      fontcolorred: '250', fontcolorgreen: '231', fontcolorblue: '200',
      fontname: 'Noto Sans 日本語', fontsize: '10', fontbold: 'Y', fontitalic: 'N',
    }))).toEqual({
      background: 'rgb(15, 136, 210)', border: 'rgb(200, 231, 250)', foreground: 'rgb(250, 231, 200)',
      fontFamily: '"Noto Sans 日本語", sans-serif', fontSize: '10pt', fontWeight: 'bold', fontStyle: 'normal',
    });
  });
  it('ignores malformed, partial and out-of-range settings without losing the source', () => {
    expect(hopNoteStyle({ text: 'x', hop_source: '{"children":[{"name":"drawshadow","text":"Y"}]}' }).shadow).toContain('rgb');
    expect(hopNoteStyle({ text: 'x', hop_source: '{invalid' })).toEqual({});
    expect(hopNoteStyle({ text: 'x', hop_source: '{"children":null}' })).toEqual({});
    const source = note({ backgroundcolorred: '999', backgroundcolorgreen: '1', backgroundcolorblue: '2', fontname: 'bad\nfont', fontsize: '999', fontbold: 'maybe' });
    const result = hopNoteStyle(source);
    expect(result.background).toBeUndefined();
    expect(result.fontFamily).toBeUndefined();
    expect(result.fontSize).toBeUndefined();
    expect(result.fontWeight).toBeUndefined();
    expect(source.hop_source).toContain('999');
  });
});
