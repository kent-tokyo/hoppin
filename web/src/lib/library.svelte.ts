// What the library shows. Kept outside the page, so the filters are still
// there when coming back from the editor.

import { i18n } from './i18n.svelte';
import {
  COL,
  everything,
  folderTree,
  loadLibrary,
  narrow,
  sorted,
  tagCounts,
  type LibraryAnswer,
  type Narrow,
} from './library';
import { nextSort, type SortState } from './table';
import { failure } from './editor/failure';

/** Rows shown at first, and added by "show more". */
const PAGE = 200;

class Library {
  answer = $state.raw<LibraryAnswer | null>(null);
  error = $state('');
  by = $state<Narrow>(everything());
  sort = $state<SortState>({ col: COL.name, dir: 'asc' });
  limit = $state(PAGE);

  files = $derived(this.answer?.files ?? []);
  found = $derived(sorted(narrow(this.files, this.by), this.sort, i18n.locale));
  shown = $derived(this.found.slice(0, this.limit));
  /** Counted without the chosen folder, to see where else there are matches. */
  anywhere = $derived(narrow(this.files, { ...this.by, folder: null }));
  folders = $derived(folderTree(this.files, this.anywhere, i18n.locale));
  tags = $derived(tagCounts(this.found, this.by.tags, i18n.locale));
  narrowed = $derived(JSON.stringify(this.by) !== JSON.stringify(everything()));

  load = async () => {
    try {
      this.answer = await loadLibrary();
      this.error = '';
    } catch (e) {
      this.error = failure(e);
    }
  };

  set = (change: Partial<Narrow>) => {
    this.by = { ...this.by, ...change };
    this.limit = PAGE;
  };
  clear = () => this.set(everything());
  toggleTag = (tag: string) =>
    this.set({ tags: this.by.tags.includes(tag) ? this.by.tags.filter((t) => t !== tag) : [...this.by.tags, tag] });
  sortBy = (col: number) => {
    this.sort = nextSort(this.sort, col) ?? { col: COL.name, dir: 'asc' };
  };
  showMore = () => (this.limit += PAGE);
}

export const library = new Library();
