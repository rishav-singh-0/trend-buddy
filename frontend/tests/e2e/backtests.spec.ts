import { expect, test, type Page } from '@playwright/test'
import { join } from 'node:path'

const dates = {
  'one session': ['31 Dec 2025', '31 Dec 2025'],
  'two sessions': ['30 Dec 2025', '31 Dec 2025'],
  'one complete week': ['22 Dec 2025', '28 Dec 2025'],
}

async function chooseTimeframe(page: Page, interval: string) {
  await page.getByLabel('Run timeframe: 1m', { exact: true }).click()
  await page.getByRole('group', { name: 'Run timeframe', exact: true })
    .getByRole('button', { name: interval, exact: true }).click()
}

async function configure(
  page: Page,
  symbols: string[],
  source: 'individual' | 'basket',
  presetName?: string,
) {
  await page.clock.setFixedTime(new Date('2025-12-31T12:00:00Z'))
  await page.goto('/')
  await page.getByRole('link', { name: 'Backtests', exact: true }).click()
  await page.getByRole('link', { name: /New backtest/ }).click()
  await page.getByRole('button', { name: 'SMA crossover', exact: true }).click()
  const strategy = page.getByRole('dialog', { name: 'SMA crossover' })
  await strategy.getByRole('combobox', { name: 'Strategy version' }).selectOption({ label: 'Version 1' })
  await expect(strategy.getByRole('button', { name: 'Continue to backtest' })).toBeDisabled()
  await strategy.getByRole('spinbutton', { name: /Fast average/ }).fill('1')
  await strategy.getByRole('spinbutton', { name: /Slow average/ }).fill('2')
  for (const symbol of symbols) {
    await strategy.getByRole('checkbox', { name: symbol, exact: true }).check()
  }
  if (source === 'basket') {
    await strategy.getByRole('button', { name: 'Save selected as basket' }).click()
    await strategy.getByRole('textbox', { name: 'Basket name' }).fill('Acceptance basket')
    await strategy.getByRole('button', { name: 'Save basket', exact: true }).click()
    await strategy.getByRole('combobox', { name: 'Select from' }).selectOption({ label: 'Saved symbol basket' })
    await strategy.getByRole('combobox', { name: 'Basket', exact: true }).selectOption({ label: 'Acceptance basket' })
  }
  if (presetName) {
    await strategy.getByRole('button', { name: 'Save as new preset' }).click()
    await strategy.getByRole('textbox', { name: 'Preset name' }).fill(presetName)
    await strategy.getByRole('button', { name: 'Save preset', exact: true }).click()
    await expect(strategy.getByRole('combobox', { name: 'Preset', exact: true })).toHaveValue(presetName)
  }
  await strategy.getByRole('link', { name: 'Continue to backtest' }).click()
}

async function fillSetup(page: Page, period: string[]) {
  const start = page.getByRole('button', { name: 'Start backtest' })
  await expect(start).toBeDisabled()
  await page.getByRole('button', { name: 'Custom', exact: true }).click()
  for (const date of period) {
    await page.getByRole('button', { name: date, exact: true }).click()
  }
  await page.getByLabel(/^Broker and transaction charges:/).click()
  await page.getByRole('group', { name: 'Broker and transaction charges', exact: true })
    .getByRole('button', { name: /^No charges/ }).click()
  const capital = page.getByRole('spinbutton', { name: 'Starting capital (INR)' })
  await capital.fill('0')
  await expect(start).toBeDisabled()
  await capital.fill('1000')
  await expect(start).toBeEnabled()
  await start.click()
}

for (const symbols of [['TITAN'], ['TITAN', 'INFY']]) {
  for (const source of ['individual', 'basket'] as const) {
    for (const [periodName, period] of Object.entries(dates)) {
      for (const interval of ['1m', '5m', '15m', '1h', '1d', '1w']) {
        if ((interval === '1w') !== (periodName === 'one complete week')) continue
        test(`backtests: ${symbols.join('+')} via ${source}, ${interval}, ${periodName}`, async ({ page }) => {
          await configure(page, symbols, source)
          if (interval !== '1m') {
            await chooseTimeframe(page, interval)
          }
          await fillSetup(page, period)
          const main = page.getByRole('main')
          await expect(main.getByText('Completed', { exact: true })).toBeVisible({ timeout: 25_000 })
          const context = await main.getByText(/Backtest #\d+ · Version/).innerText()
          const run = context.match(/Backtest #(\d+).*Version 1/)
          expect(run, 'A saved run identifies its strategy version').not.toBeNull()
          await page.getByRole('link', { name: 'Backtests', exact: true }).click()
          await page.getByRole('link', { name: `View stats for run #${run![1]}` }).click()
          await expect(main.getByRole('heading', { name: 'SMA crossover' })).toBeVisible()
          const savedPeriod = periodName === 'one session'
            ? '2025-12-31 to 2025-12-31'
            : periodName === 'two sessions' ? '2025-12-30 to 2025-12-31' : '2025-12-22 to 2025-12-28'
          const summary = main.getByText(new RegExp(`${interval} strategy timeframe`))
          await expect(summary).toContainText(savedPeriod)
          for (const symbol of symbols) await expect(summary).toContainText(symbol)
          if (interval !== '1m') await expect(summary).toContainText('1m source candles')
          if (interval === '1w') {
            await main.getByRole('link', { name: 'Execution trace, coverage, and run inputs' }).click()
            await main.getByRole('checkbox', { name: 'Fills only' }).uncheck()
            for (const symbol of symbols) {
              await expect(main.getByText(new RegExp(`26 Dec 2025.* · ${symbol} · skipped`))).toBeVisible()
            }
          }
          if (interval === '1m') {
            // One share buys at ₹104 and closes at ₹105 at cutoff. In the
            // two-session run, the first share instead sells at ₹99 on day two.
            const gains = symbols.length * (periodName === 'one session' ? 1 : -4)
            const equity = new Intl.NumberFormat('en-IN', { style: 'currency', currency: 'INR' })
              .format(1000 + gains)
            await expect(main.getByRole('img', { name: `Strategy equity ends at ${equity}.` })).toBeVisible()
          }
        })
      }
    }
  }
}

test('backtests: weekly timeframe rejects a range with no complete week', async ({ page }) => {
  await configure(page, ['TITAN'], 'individual')
  await chooseTimeframe(page, '1w')
  await fillSetup(page, dates['two sessions'])
  await expect(page.getByText('Weekly backtests need at least one complete Monday–Sunday week.', { exact: true })).toBeVisible()
  await expect(page.getByRole('heading', { name: 'Backtest setup' })).toBeVisible()
})

test('backtests: missing history identifies the symbol without dropping it', async ({ page }) => {
  await configure(page, ['TITAN', 'TCS'], 'individual')
  await fillSetup(page, dates['two sessions'])
  await expect(page.getByText(/missing.*one-minute candles.*for TCS/)).toBeVisible()
  await page.getByText('Show missing candles (IST)', { exact: true }).click()
  await expect(page.getByText(/31 Dec 2025, 09:15/)).toBeVisible()
  await expect(page.getByRole('heading', { name: 'Backtest setup' })).toBeVisible()
})

test('backtests: no qualifying trade keeps the starting capital intact', async ({ page }) => {
  await configure(page, ['TCS'], 'individual')
  await fillSetup(page, ['30 Dec 2025', '30 Dec 2025'])
  const report = page.getByRole('main')
  await expect(report.getByText('Completed', { exact: true })).toBeVisible({ timeout: 25_000 })
  await expect(report.getByRole('img', { name: 'Strategy equity ends at ₹1,000.00.' })).toBeVisible()
  await report.getByRole('link', { name: 'Execution trace, coverage, and run inputs' }).click()
  await report.getByText('Execution and benchmark totals', { exact: true }).click()
  for (const label of ['Strategy exits won', 'Exits won including square-offs']) {
    await expect(report.getByText(label, { exact: true }).locator('..').locator('dd')).toHaveText('—')
  }
  await report.getByRole('link', { name: 'Trade explorer' }).click()
  await expect(report.getByText(/No fills for TCS/i)).toBeVisible()
})

test('backtests: editing a preset does not rewrite a saved run', async ({ page }) => {
  const name = 'Preset used by saved run'
  await configure(page, ['TITAN'], 'individual', name)
  await fillSetup(page, dates['one session'])
  const main = page.getByRole('main')
  await expect(main.getByText('Completed', { exact: true })).toBeVisible({ timeout: 25_000 })
  const run = (await main.getByText(/Backtest #\d+ · Version/).innerText()).match(/Backtest #(\d+)/)
  expect(run).not.toBeNull()

  await page.getByRole('link', { name: 'Strategies', exact: true }).click()
  await page.getByRole('button', { name: 'SMA crossover', exact: true }).click()
  const strategy = page.getByRole('dialog', { name: 'SMA crossover' })
  await strategy.getByRole('combobox', { name: 'Preset', exact: true }).selectOption(name)
  await strategy.getByRole('spinbutton', { name: /Slow average/ }).fill('5')
  const update = strategy.getByRole('button', { name: 'Update preset' })
  await update.click()
  await expect(update).toBeDisabled()

  await strategy.getByRole('button', { name: 'Close dialog' }).click()
  await page.getByRole('link', { name: 'Backtests', exact: true }).click()
  await page.getByRole('link', { name: `View stats for run #${run![1]}` }).click()
  await main.getByRole('link', { name: 'Trade explorer' }).click()
  await main.getByRole('link', { name: 'Execution trace, coverage, and run inputs' }).click()
  await main.getByRole('link', { name: 'Run again with changes' }).click()
  const original = main.getByRole('region', { name: 'Draft from Strategies' })
  await expect(original.getByText('2 candles', { exact: true })).toBeVisible()
  await expect(original.getByText('5 candles', { exact: true })).toHaveCount(0)
})

test('backtests: Turn of the month completes with mock ETF inputs', async ({ page }) => {
  const draft = new URLSearchParams({
    strategy: 'turn_of_the_month', version: '1', symbols: 'NIFTYBEES',
    parameters: JSON.stringify({ exitSession: 4, turnoverCap: 0.01 }),
    sessionDate: '2025-01-31', endSessionDate: '2025-02-06',
  })
  await page.goto('/backtests/setup?' + draft)
  await page.getByLabel('Historical observations (JSON)')
    .setInputFiles(join(process.env.E2E_SCENARIO!, 'niftybees-observations.json'))
  await expect(page.getByLabel('Broker and transaction charges: No charges')).toBeVisible()
  await page.getByRole('button', { name: 'Start backtest' }).click()
  await expect(page.getByText('Completed', { exact: true })).toBeVisible({ timeout: 25_000 })
  const runId = new URL(page.url()).searchParams.get('run')
  expect(runId).not.toBeNull()
  const response = await page.request.get('/api/backtests/' + runId)
  expect(response.ok()).toBe(true)
  const saved = await response.json()
  expect(saved).toMatchObject({
    inputs: { stocks: [{ symbol: 'NIFTYBEES', revision: expect.any(String) }], costs: { chargePaise: 0 } },
    result: { tradesClosed: 1, openUnits: 0 },
  })
  await page.getByRole('link', { name: 'Execution trace, coverage, and run inputs' }).click()
  await page.getByRole('button', { name: 'Run again with the same inputs' }).click()
  await page.waitForURL(url => url.searchParams.has('run') && url.searchParams.get('run') !== runId)
  await expect(page.getByText('Completed', { exact: true })).toBeVisible({ timeout: 25_000 })
  const repeated = await page.request.get('/api/backtests/' + new URL(page.url()).searchParams.get('run'))
  expect(repeated.ok()).toBe(true)
  const { build, inputs, result } = await repeated.json()
  expect({ build, inputs, result }).toEqual({ build: saved.build, inputs: saved.inputs, result: saved.result })
})
