import { describe, expect, it } from 'vitest';
import { COL, everything, folderTree, narrow, readTags, sorted, tagCounts, type LastResult, type LibraryFile } from './library';

const file = (path: string, tags: string[] = [], result: LastResult | null = null, at = 1): LibraryFile => ({
  path,
  name: path.split('/').pop()!.replace('.toml', ''),
  description: '',
  tags,
  kind: path.includes('job') ? 'workflow' : 'pipeline',
  format: 'hoppin',
  steps: ['読込'],
  types: ['csv-input'],
  modified: at,
  problem: null,
  last_run: result && { id: 1, at, result },
});

const files = [
  file('top.toml', ['日次'], 'ok', 5),
  file('経理/売上10.toml', ['月次', '経理'], 'failed', 3),
  file('経理/月次/売上2.toml', ['月次'], 'partial', 4),
  file('経理部/job.toml', ['月次']),
];
const paths = (n: Partial<ReturnType<typeof everything>>) => narrow(files, { ...everything(), ...n }).map((f) => f.path);

describe('library', () => {
  it('narrows by folder, without mixing up names that start alike', () => {
    expect(paths({})).toHaveLength(4);
    expect(paths({ folder: '経理' })).toEqual(['経理/売上10.toml', '経理/月次/売上2.toml']);
    expect(paths({ folder: '' })).toEqual(['top.toml']);
  });
  it('narrows by tags, kind, last result and words together', () => {
    expect(paths({ tags: ['月次', '経理'] })).toEqual(['経理/売上10.toml']);
    expect(paths({ kind: 'workflow' })).toEqual(['経理部/job.toml']);
    expect(paths({ result: 'failed' })).toHaveLength(2);
    expect(paths({ result: 'never' })).toEqual(['経理部/job.toml']);
    expect(paths({ query: '月次 ＣＳＶ', result: 'failed' })).toHaveLength(2);
    expect(paths({ query: '大阪' })).toEqual([]);
  });
  it('lists folders parents first and tags with counts', () => {
    expect(folderTree(files, narrow(files, { ...everything(), tags: ['経理'] }), 'ja')).toEqual([
      { path: '経理', name: '経理', depth: 0, count: 1 },
      { path: '経理/月次', name: '月次', depth: 1, count: 0 },
      { path: '経理部', name: '経理部', depth: 0, count: 0 },
    ]);
    expect(tagCounts([files[0]], ['月次']).map((t) => [t.tag, t.count]).sort()).toEqual([['日次', 1], ['月次', 0]].sort());
  });
  it('sorts numbers in names by value, and files never run last', () => {
    const two = files.slice(1, 3);
    expect(sorted(two, { col: COL.name, dir: 'asc' }, 'ja').map((f) => f.name)).toEqual(['売上2', '売上10']);
    for (const dir of ['asc', 'desc'] as const) {
      expect(sorted(files, { col: COL.run, dir }).at(-1)!.path).toBe('経理部/job.toml');
    }
    expect(sorted(files, { col: COL.run, dir: 'desc' })[0].path).toBe('top.toml');
  });
  it('reads tags typed with Japanese commas', () => {
    expect(readTags(' 月次、経理,, 月次\n日次')).toEqual(['月次', '経理', '日次']);
  });
});
