import { describe, expect, it } from 'vitest';
import { History } from './history';

describe('History', () => {
  it('undoes and redoes changes in order', () => {
    const h = new History(10);
    h.record('a');
    h.record('b');
    h.record('c');
    expect(h.undo()).toBe('b');
    expect(h.undo()).toBe('a');
    expect(h.undo()).toBeNull();
    expect(h.redo()).toBe('b');
    expect(h.redo()).toBe('c');
    expect(h.redo()).toBeNull();
  });

  it('ignores the state it already has, as after an undo', () => {
    const h = new History(10);
    h.record('a');
    h.record('b');
    const s = h.undo()!;
    h.record(s);
    expect(h.canRedo).toBe(true);
    expect(h.redo()).toBe('b');
  });

  it('drops the redo states after a new change', () => {
    const h = new History(10);
    h.record('a');
    h.record('b');
    h.undo();
    h.record('x');
    expect(h.canRedo).toBe(false);
    expect(h.undo()).toBe('a');
  });

  it('undoes the moves of one drag together', () => {
    const h = new History(10);
    h.record('a');
    h.record('drag 1', 'move 1');
    h.record('drag 2', 'move 1');
    h.record('edit');
    h.record('drag 3', 'move 2');
    h.record('drag 4', 'move 2');
    expect(h.undo()).toBe('edit');
    expect(h.undo()).toBe('drag 2');
    expect(h.undo()).toBe('a');
  });

  it('keeps at most `limit` states', () => {
    const h = new History(2);
    for (let i = 0; i < 5; i++) h.record(String(i));
    expect(h.undo()).toBe('3');
    expect(h.undo()).toBe('2');
    expect(h.undo()).toBeNull();
  });
});
