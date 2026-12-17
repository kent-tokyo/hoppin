/// <reference types="vitest/config" />
import { defineConfig } from 'vite';
import { svelte } from '@sveltejs/vite-plugin-svelte';

// The build goes into hoppin-server, which embeds it in the binary.
export default defineConfig({
  plugins: [svelte()],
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
