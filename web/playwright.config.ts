import { defineConfig } from '@playwright/test';

// Browser tests for the web UI. They drive `hoppin serve` (build it first:
// `npm run build && cargo build -p hoppin`), started in e2e/.work with sample
// files. HOPPIN_BIN picks another binary; PW_CHROMIUM another Chromium.
const PORT = 4590;

export default defineConfig({
  testDir: 'e2e',
  timeout: 60_000,
  fullyParallel: false,
  workers: 1,
  reporter: process.env.CI ? [['list'], ['github']] : 'list',
  use: {
    baseURL: `http://127.0.0.1:${PORT}`,
    locale: 'en-US',
    viewport: { width: 1440, height: 900 },
    trace: 'off',
    launchOptions: process.env.PW_CHROMIUM ? { executablePath: process.env.PW_CHROMIUM } : {},
  },
  webServer: {
    command: `node e2e/serve.mjs ${PORT}`,
    url: `http://127.0.0.1:${PORT}/`,
    reuseExistingServer: false,
    timeout: 30_000,
  },
});
