import { describe, expect, it } from 'vitest';
import { readProblem } from './problemText';

describe('definition messages', () => {
  it('finds the settings a step needs', () => {
    expect(readProblem('step 2 (`東京`): a filter step needs `condition`')).toEqual({ kind: 'needs', type: 'filter', keys: ['condition'], either: false });
    expect(readProblem('step 1 (`a`): a group-by step needs `group` (group = ["区分"]) and / or `aggregates` (aggregates = { "合計" = "sum(金額)" })'))
      .toEqual({ kind: 'needs', type: 'group-by', keys: ['group', 'aggregates'], either: false });
    expect(readProblem('x: a lookup step needs `keys` (keys = { "a" = "b" }) and `values` (values = ["c"])'))
      .toEqual({ kind: 'needs', type: 'lookup', keys: ['keys', 'values'], either: false });
    expect(readProblem('x: an if-null step needs `columns` (columns = { "備考" = "なし" }) or `all` (all = "0")'))
      .toEqual({ kind: 'needs', type: 'if-null', keys: ['columns', 'all'], either: true });
    expect(readProblem('x: a db-input step needs either `query` or `table`, not both')).toBeNull();
  });
  it('finds a setting that does not exist', () => {
    expect(readProblem('step 2 (`a`): unknown setting `colums` in a select step (did you mean `columns`?)'))
      .toEqual({ kind: 'unknown', key: 'colums', type: 'select', suggestion: 'columns' });
    expect(readProblem('unknown setting `zz` in a filter step (settings: condition)')).toEqual({ kind: 'unknown', key: 'zz', type: 'filter', suggestion: null });
    expect(readProblem('something else')).toBeNull();
  });
});
