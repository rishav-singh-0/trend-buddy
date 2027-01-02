import { execFileSync } from 'node:child_process'
import { rename, writeFile } from 'node:fs/promises'
import { join } from 'node:path'
import { expect, test, type Page } from '@playwright/test'

const scenario = process.env.E2E_SCENARIO!

test.beforeEach(async () => {
  // Isolation only: no paper scenario depends on another scenario closing its run.
  const container = process.env.E2E_DB_CONTAINER
  if (!container || !/^[a-f0-9]{64}$/.test(container)) throw new Error('Missing disposable database container')
  const project = execFileSync('docker', [
    'inspect', '--format', '{{index .Config.Labels "com.docker.compose.project"}}', container,
  ], { encoding: 'utf8' }).trim()
  if (!/^trend-buddy-e2e-\d+$/.test(project)) throw new Error('Refusing to reset a non-test database')
  execFileSync('docker', [
    'exec', container, 'psql', '-U', 'e2e', '-d', 'e2e', '-v', 'ON_ERROR_STOP=1', '-c',
    'BEGIN; SELECT id FROM paper_account FOR UPDATE; DELETE FROM paper_runs; COMMIT;',
  ])
})

async function scenarioValue(name: string, value: string) {
  const path = join(scenario, name)
  await writeFile(`${path}.new`, `${value}\n`)
  await rename(`${path}.new`, path)
}

async function marketTime(time: string) {
  await scenarioValue('time', `2025-12-31 ${time}`)
}

async function liquidity(shares: number) {
  await scenarioValue('liquidity', String(shares))
}

async function quoteAt(page: Page, time: string) {
  await marketTime(time)
  const exchangeTime = Date.parse(`2025-12-31T${time}Z`)
  // A WebSocket send does not mean the paper worker has applied the quote yet.
  await expect.poll(async () => {
    const response = await page.request.get('/api/paper-runs')
    if (!response.ok()) return null
    const { runs } = await response.json()
    return Date.parse(runs[0]?.valuationTime)
  }, { timeout: 15_000 }).toBe(exchangeTime)
}

async function reopenRunning(page: Page) {
  await expect(async () => {
    await page.reload()
    await expect(page.getByText('Running', { exact: true }).first()).toBeVisible({ timeout: 1_000 })
  }).toPass({ timeout: 15_000 })
}

async function deployBeforeOpen(page: Page, symbol: string, tariff: string) {
  await page.goto('/strategies')
  await page.getByRole('button', { name: 'Settings', exact: true }).click()
  await page.getByLabel('Live data provider').selectOption({ label: 'Zerodha' })
  await page.getByRole('button', { name: 'Save providers' }).click()
  await expect(page.getByText('Provider settings saved.')).toBeVisible()
  await page.getByRole('button', { name: 'Settings', exact: true }).click()

  await page.getByRole('button', { name: 'SMA crossover', exact: true }).click()
  const strategy = page.getByRole('dialog', { name: 'SMA crossover' })
  await strategy.getByRole('checkbox', { name: symbol, exact: true }).check()
  await strategy.getByRole('spinbutton', { name: /Fast average/ }).fill('1')
  await strategy.getByRole('spinbutton', { name: /Slow average/ }).fill('2')
  await strategy.getByRole('link', { name: 'Continue to deploy' }).click()
  await expect(page.getByRole('heading', { name: 'Deployment review' })).toBeVisible()
  await expect(page.getByText('Waiting for market open', { exact: true })).toBeVisible()
  await page.getByRole('spinbutton', { name: /^Shares/ }).fill('2')
  await page.getByRole('spinbutton', { name: /Proposed allocation/ }).fill('1000')
  await page.getByRole('combobox', { name: 'Order type' }).selectOption({ label: 'Market' })
  const confirm = page.getByRole('button', { name: 'Confirm paper deployment' })
  await expect(confirm).toBeDisabled()
  await page.getByRole('combobox', { name: 'Paper account tariff' }).selectOption(tariff)
  await confirm.click()

  await expect(page.getByText('Waiting for market open', { exact: true }).first()).toBeVisible()
  await expect(page.getByText(`0 ${symbol}.NSE shares`, { exact: true })).toBeVisible()
}

test('paper: scheduled deployment stays flat before market open', async ({ page }) => {
  await marketTime('03:40:00')
  await liquidity(100)
  await deployBeforeOpen(page, 'TCS', 'zerodhaNseCashV1')
  await expect(page.getByText('Zerodha NSE cash v1', { exact: true })).toBeVisible()
  await page.getByRole('tab', { name: 'Orderbook' }).click()
  await expect(page.getByRole('row').filter({ hasText: /buy|sell/i })).toHaveCount(0)
  await page.getByRole('tab', { name: 'Overview' }).click()
  await page.getByRole('link', { name: 'Soft close', exact: true }).click()
  await page.getByRole('button', { name: 'Confirm soft close' }).click()
  await expect(page.getByText(/Soft close complete/)).toBeVisible()
  await page.goto('/deploy/start')
  await expect(page.getByText('Zerodha NSE cash v1', { exact: true })).toBeVisible()
  await expect(page.getByRole('combobox', { name: 'Paper account tariff' })).toHaveCount(0)
})

for (const mode of ['soft close', 'square-off'] as const) {
  test(`paper: incoming-market deployment through ${mode}`, async ({ page }) => {
    test.setTimeout(125_000)
    await marketTime('03:40:00')
    await liquidity(mode === 'soft close' ? 1 : 100)
    const symbol = mode === 'soft close' ? 'INFY' : 'TITAN'
    await deployBeforeOpen(page, symbol, mode === 'soft close' ? 'none' : 'growwNseCashV1')
    // Deliver one completed candle and a fresh quote at each market step.
    for (const minute of [46, 47, 48, 49]) {
      for (const seconds of ['02', '06']) await quoteAt(page, `03:${minute}:${seconds}`)
    }
    const filled = mode === 'soft close' ? 1 : 2
    const position = page.getByText(`${filled} ${symbol}.NSE shares`, { exact: true })
    await expect.soft(position, 'A fill is visible without reloading').toBeVisible()
    await page.reload()
    await expect(position, 'The fill is still visible after reopening the run').toBeVisible()
    await page.getByRole('tab', { name: 'Orderbook' }).click()
    const buyOrder = page.getByRole('row').filter({ hasText: /Buy · 2/ })
    await expect(buyOrder.getByText(`${filled} filled`, { exact: true })).toBeVisible()
    await expect(buyOrder.getByRole('cell', { name: /^₹105\.00/ })).toBeVisible()
    await buyOrder.getByRole('button', { name: /Order details/ }).click()
    const details = page.getByRole('dialog')
    await expect(details).toContainText(mode === 'soft close' ? 'Charges ₹0.00' : /Charges ₹[1-9]/)
    await details.getByRole('button', { name: 'Close' }).click()
    await page.getByRole('tab', { name: 'Overview' }).click()

    await page.getByRole('button', { name: 'Pause', exact: true }).click()
    await expect(page.getByRole('button', { name: 'Pause', exact: true })).toHaveCount(0)
    await page.getByRole('button', { name: 'Resume', exact: true }).click()
    await expect(page.getByRole('button', { name: 'Pause', exact: true })).toBeVisible()
    await quoteAt(page, '03:49:08')
    await reopenRunning(page)

    await liquidity(-1)
    const reconcile = page.getByRole('button', { name: 'Reconcile feed gap' })
    await expect.soft(reconcile, 'The feed interruption is visible without reloading').toBeVisible({ timeout: 15_000 })
    await page.reload()
    await reconcile.click()
    await liquidity(100)
    await page.getByRole('button', { name: 'Review and resume' }).click()
    await page.getByRole('dialog').getByRole('button', { name: 'Resume', exact: true }).click()
    await quoteAt(page, '03:49:10')
    await reopenRunning(page)
    await expect(position).toBeVisible()

    if (mode === 'soft close') {
      await page.getByRole('link', { name: 'Soft close', exact: true }).click()
      await page.getByRole('button', { name: 'Confirm soft close' }).click()
      await expect(page.getByText(/Soft close complete.*1 share.*retained/)).toBeVisible()
    } else {
      await page.getByRole('link', { name: 'Square off', exact: true }).click()
      await page.getByRole('button', { name: 'Confirm square-off' }).click()
      await marketTime('03:49:14')
      await expect(page.getByText('Square-off complete. The run is flat.', { exact: true })).toBeVisible({ timeout: 20_000 })
    }
  })
}
