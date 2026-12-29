import { defineConfig, devices } from '@playwright/test';
import os from 'os';
import path from 'path';
import { fileURLToPath } from 'url';

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);

const TEST_PORT = 18999;
const TEST_DB = path.resolve(__dirname, '../target/e2e-test.db');
const TEST_PLUGINS_DIR = process.env.MOP_E2E_PLUGINS_DIR
  ? path.resolve(process.env.MOP_E2E_PLUGINS_DIR)
  : path.resolve(__dirname, '../target/e2e-plugins');
const TEST_RUN_DIR = path.join(os.tmpdir(), 'mop-e2e-run');

export default defineConfig({
  testDir: './tests',
  fullyParallel: false,
  workers: 1,
  forbidOnly: !!process.env.CI,
  retries: process.env.CI ? 1 : 0,
  globalSetup: './global-setup.ts',
  globalTeardown: './global-teardown.ts',
  reporter: [['list'], ['html', { open: 'never' }]],
  use: {
    baseURL: `http://127.0.0.1:${TEST_PORT}`,
    trace: 'on-first-retry',
    screenshot: 'only-on-failure',
  },
  projects: [
    {
      name: 'chromium',
      use: { ...devices['Desktop Chrome'] },
    },
  ],
  webServer: {
    command: `sh -c "rm -f ${TEST_DB}* && cargo run -p mop-cli -- serve --bind 127.0.0.1:${TEST_PORT} --db-path ${TEST_DB} --fake-backend --plugins-dir ${TEST_PLUGINS_DIR} --plugins-run-dir ${TEST_RUN_DIR} 2>&1 | tee target/mop-server.log"`,
    cwd: path.resolve(__dirname, '..'),
    url: `http://127.0.0.1:${TEST_PORT}/health`,
    reuseExistingServer: false,
    timeout: 120000,
  },
});
