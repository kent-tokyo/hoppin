/// <reference types="vitest/config" />
import { defineConfig } from 'vite';
import { svelte } from '@sveltejs/vite-plugin-svelte';
// @ts-ignore: no Node types in this project
// @ts-ignore: no Node types in this project
import { readFileSync } from 'node:fs';
// @ts-ignore
// @ts-ignore: no Node types in this project
import { fileURLToPath } from 'node:url';

/** The guides the AI chat reads, carried inside the built UI. */
const aiDocs = {
  name: 'hoppin-ai-docs',
  generateBundle(this: { emitFile(f: { type: 'asset'; fileName: string; source: string }): void }) {
    for (const name of ['pipelines.md', 'workflows.md']) {
      const source = readFileSync(fileURLToPath(new URL(`../docs/${name}`, import.meta.url)), 'utf8');
      this.emitFile({ type: 'asset', fileName: `ai-docs/${name}`, source });
    }
  },
};

// The build goes into hoppin-server, which embeds it in the binary.
export default defineConfig({
  plugins: [svelte(), aiDocs],
  build: {
    outDir: '../crates/hoppin-server/ui-dist',
    emptyOutDir: true,
    target: 'es2022',
  },
  server: {
    // `npm run dev` talks to `hoppin serve` (cargo run -p hoppin -- serve).
    proxy: { '/api': 'http://127.0.0.1:4580' },
  },
  // `npm test`: unit tests. The browser tests in e2e/ run with `npm run e2e`.
  test: { include: ['src/**/*.test.ts'] },
});
