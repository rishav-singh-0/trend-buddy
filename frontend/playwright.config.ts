import { readFileSync } from 'node:fs'
import { defineConfig, devices } from '@playwright/test'

const suite = process.env.E2E_SUITE
const connected = suite === 'connected'
const baseURL = connected ? process.env.E2E_CONNECTED_URL : process.env.E2E_BASE_URL
if (!baseURL) {
  throw new Error(connected ? 'Set E2E_CONNECTED_URL for the provider check.' : 'Run npm run test:e2e to start the disposable app and database.')
}

const required = readFileSync(new URL('./tests/e2e/required.txt', import.meta.url), 'utf8')
  .split('\n')
  .filter(Boolean)
  .map(title => new RegExp(title.replace(/[.*+?^${}()|[\]\\]/g, '\\$&') + '$'))

if (suite && !['required', 'pending', 'connected'].includes(suite)) {
  throw new Error('E2E_SUITE must be required, pending, or connected.')
}

export default defineConfig({
  grep: suite === 'required' ? required : undefined,
  grepInvert: suite === 'pending' ? required : undefined,
  testDir: './tests/e2e',
  testMatch: connected ? '**/provider-connected.spec.ts' : '**/*.spec.ts',
  testIgnore: connected ? [] : '**/provider-connected.spec.ts',
  globalSetup: connected ? undefined : './tests/e2e/seed.ts',
  // Paper account and saved workspace data belong to the same trader.
  workers: 1,
  timeout: 45_000,
  expect: { timeout: 8_000 },
  forbidOnly: Boolean(process.env.CI),
  reporter: [['list'], ['html', { open: 'never' }]],
  use: {
    ...devices['Desktop Chrome'],
    baseURL,
    actionTimeout: 8_000,
    navigationTimeout: 15_000,
    trace: 'retain-on-failure',
  },
})
