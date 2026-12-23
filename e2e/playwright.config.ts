import { defineConfig, devices } from '@playwright/test';

// Every test has a simulator of its own (vswitcher.ts), so they can run beside each other.
export default defineConfig({
  testDir: 'tests',
  fullyParallel: true,
  forbidOnly: true,
  retries: 0,
  timeout: 30_000,
  expect: { timeout: 5_000 },
  reporter: [['list'], ['html', { open: 'never' }]],
  use: { trace: 'retain-on-failure' },
  projects: [
    { name: 'computer', use: { ...devices['Desktop Chrome'] } },
    { name: 'phone', use: { ...devices['iPhone 15'] } },
    { name: 'tablet', use: { ...devices['Galaxy Tab S9'] } },
  ],
});
