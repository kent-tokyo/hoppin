// The pipeline unit tests in the folder and their results.

import { listTests, runTest, type Secrets, type TestFile, type TestResult } from '../pipeline';
import { failure } from './failure';

export class UnitTests {
  show = $state(false);
  list = $state<{ folder: string; tests: TestFile[] } | null>(null);
  results = $state<Record<string, TestResult | 'running'>>({});
  error = $state('');
  done = $derived(Object.values(this.results).filter((r): r is TestResult => r !== 'running'));
  running = $derived(Object.values(this.results).includes('running'));
  #secrets: () => Secrets;

  constructor(secrets: () => Secrets) {
    this.#secrets = secrets;
  }

  load = async () => {
    try {
      this.list = await listTests();
      this.error = '';
    } catch (e) {
      this.error = failure(e);
    }
  };

  runOne = async (path: string) => {
    this.results = { ...this.results, [path]: 'running' };
    try {
      const r = await runTest(path, this.#secrets());
      this.results = { ...this.results, [path]: r };
      this.error = '';
    } catch (e) {
      this.results = Object.fromEntries(Object.entries(this.results).filter(([k]) => k !== path));
      this.error = failure(e);
    }
  };

  runAll = async () => {
    for (const tf of this.list?.tests ?? []) if (!tf.problem) await this.runOne(tf.path);
  };
}
