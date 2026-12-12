import { defineConfig } from '@playwright/test';

export default defineConfig({
  testDir: '.',
  testMatch: '*.spec.mjs',
  globalSetup: './global-setup.mjs',
  timeout: 60000,
  workers: 4,
  fullyParallel: true,
  reporter: [['list']],
  use: { browserName: 'chromium', acceptDownloads: false },
});
