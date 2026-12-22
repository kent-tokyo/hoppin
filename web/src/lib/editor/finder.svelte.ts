// Finding pipelines and workflows in the folder.

import { findFiles, type FoundFile } from '../pipeline';
import { failure } from './failure';

export class Finder {
  show = $state(false);
  query = $state('');
  found = $state<{ folder: string; files: FoundFile[]; more: boolean } | null>(null);
  error = $state('');
  #timer: ReturnType<typeof setTimeout> | undefined;

  search = (now = false) => {
    clearTimeout(this.#timer);
    const q = this.query;
    this.#timer = setTimeout(
      async () => {
        try {
          const a = await findFiles(q);
          if (q === this.query) {
            this.found = a;
            this.error = '';
          }
        } catch (e) {
          this.error = failure(e);
        }
      },
      now ? 0 : 200,
    );
  };
}
