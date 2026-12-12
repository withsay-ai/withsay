import { defineConfig } from '@playwright/test';

export default defineConfig({
  testDir: '.',
  testMatch: '*.spec.mjs',
  globalSetup: './global-setup.mjs',
  timeout: 60000,
  workers: 2,
  reporter: [['list']],
  use: { browserName: 'chromium', acceptDownloads: false },
});
