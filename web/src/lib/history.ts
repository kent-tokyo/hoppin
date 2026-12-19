// Undo and redo for the pipeline editor: a list of earlier states (as JSON).

export class History {
  private past: string[] = [];
  private future: string[] = [];
  private current: string | null = null;
  private lastGroup: string | undefined;

  /** `limit`: states kept. */
  constructor(private limit = 200) {}

  /**
   * Notes the state `s` after a change. The first call sets the start.
   * Changes with the same `group` one after another (the moves of one drag)
   * are undone together.
   */
  record(s: string, group?: string): void {
    if (this.current === null) {
      this.current = s;
      return;
    }
    if (s === this.current) return;
    if (group === undefined || group !== this.lastGroup || !this.past.length) {
      this.past.push(this.current);
      if (this.past.length > this.limit) this.past.shift();
    }
    this.current = s;
    this.future = [];
    this.lastGroup = group;
  }

  /** The state before the last change, or null. */
  undo(): string | null {
    const s = this.past.pop();
    if (s === undefined || this.current === null) return null;
    this.future.push(this.current);
    this.current = s;
    this.lastGroup = undefined;
    return s;
  }

  /** The state the last undo left, or null. */
  redo(): string | null {
    const s = this.future.pop();
    if (s === undefined || this.current === null) return null;
    this.past.push(this.current);
    this.current = s;
    this.lastGroup = undefined;
    return s;
  }

  get canUndo(): boolean {
    return this.past.length > 0;
  }

  get canRedo(): boolean {
    return this.future.length > 0;
  }
}
