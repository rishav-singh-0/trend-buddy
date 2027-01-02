import { expect, test } from '@playwright/test'

const pages = [
  { name: 'Dashboard', path: '/', content: 'Recent backtests' },
  { name: 'Portfolio', path: '/portfolio', content: 'Holdings breakdown' },
  { name: 'Strategies', path: '/strategies', content: 'Strategies' },
  { name: 'Backtests', path: '/backtests', content: 'Run history' },
  { name: 'Deploy', path: '/deploy', content: 'Deploy' },
]

for (const { name, path, content } of pages) {
  test(`workspace: ${name} opens and survives reload`, async ({ page }) => {
    await page.goto('/')
    await page.getByRole('link', { name, exact: true }).click()
    await expect(page).toHaveURL(url => url.pathname === path)
    const heading = page.getByRole('heading', { name: content, exact: true })
    await expect(heading).toBeVisible()
    await page.reload()
    await expect(heading).toBeVisible()
    await expect(page.getByRole('alert')).toHaveCount(0)
  })
}

test('workspace: Market Data is no longer a standalone page', async ({ page, request }) => {
  await page.goto('/')
  await expect(page.getByRole('link', { name: 'Market Data', exact: true })).toHaveCount(0)
  expect((await request.get('/market-data')).status()).toBe(404)
})

test('workspace: Portfolio lists pledged shares and Coin fund units', async ({ page }) => {
  const holding = { quantity: 0, t1Quantity: 0, usedQuantity: 0, averagePrice: 10, lastPrice: 100 }
  await page.route(/\/api\/broker\/zerodha(?:-kite-cli)?\/holdings$/, route => route.fulfill({ json: {
    broker: 'Zerodha', fetchedAt: '2026-11-30T10:00:00Z', cached: false, holdings: [
      { ...holding, symbol: 'PLEDGED', exchange: 'NSE', isin: 'INE000000001', collateralQuantity: 5 },
      { ...holding, symbol: 'EXAMPLEETF', exchange: 'NSE', isin: 'INF000000002', quantity: 2 },
      { ...holding, symbol: 'INF000000001', isin: 'INF000000001', exchange: 'MF', coinFund: true,
        fundName: 'Example Global Technology and Innovation Exchange Traded Fund of Funds — Direct Growth Plan',
        quantity: 2.125, collateralQuantity: 0.5 },
    ],
  } }))
  await page.route('**/api/broker/portfolio/classifications', route => route.fulfill({ json: {
    instruments: { INE000000001: { asset: 'equity' }, INF000000002: { asset: 'fund' } },
  } }))
  await page.goto('/portfolio')
  const positions = page.getByRole('region', { name: 'Positions' })
  const rows = positions.getByRole('row').filter({ has: page.getByRole('rowheader') })
  await expect(rows).toHaveCount(3)
  await expect(rows.first()).toContainText('PLEDGED')
  await expect(positions.getByRole('row', { name: /PLEDGED.*Stocks.*500/ })).toBeVisible()
  await expect(positions.getByRole('row', { name: /Example Global Technology.*Mutual funds.*263/ })).toBeVisible()
  const breakdown = page.getByRole('heading', { name: 'Holdings breakdown' })
  expect((await positions.boundingBox())!.y).toBeGreaterThan((await breakdown.boundingBox())!.y)

  await positions.getByRole('button', { name: 'Current value', exact: true }).click()
  await expect(rows.first()).toContainText('EXAMPLEETF')
  await expect(positions.getByRole('columnheader', { name: 'Current value' })).toHaveAttribute('aria-sort', 'ascending')
  const filter = positions.getByRole('combobox', { name: 'Asset type' })
  await filter.selectOption('etf')
  await expect(rows).toHaveCount(1)
  await expect(rows.first()).toContainText('EXAMPLEETF')
  await expect(page.getByText('3 holdings · All terms · All asset types')).toBeVisible()
  await filter.selectOption('all')
  const search = positions.getByRole('searchbox', { name: 'Search holdings' })
  await search.fill('INF000000001')
  await expect(rows).toHaveCount(1)
  await expect(rows.first()).toContainText('Example Global Technology')
  await search.fill('no match')
  await expect(positions.getByRole('status')).toHaveText('No holdings match these filters.')

  await search.fill('')
  await expect(rows).toHaveCount(3)
  const fund = rows.filter({ hasText: 'Example Global Technology' })
  for (const width of [1280, 1000, 820, 600, 375, 320]) {
    await page.setViewportSize({ width, height: 800 })
    const layout = await fund.evaluate(row => {
      const bounds = row.closest('section')!
      const cell = row.querySelector('th')!
      return {
        display: getComputedStyle(row).display,
        noOverflow: bounds.scrollWidth <= bounds.clientWidth,
        nameWraps: getComputedStyle(cell).whiteSpace === 'normal' && cell.scrollWidth <= cell.clientWidth,
      }
    })
    expect(layout, `Positions at ${width}px`).toEqual({
      display: width >= 1000 ? 'table-row' : 'grid', noOverflow: true, nameWraps: true,
    })
  }
})

test('workspace: Portfolio loads the selected saved date on apply and retries a failed read', async ({ page }) => {
  const holding = { exchange: 'NSE', isin: '', quantity: 1, t1Quantity: 0, usedQuantity: 0, averagePrice: 10, lastPrice: 100 }
  const earlier = '2026-11-27'
  let reads = 0
  await page.route(/\/api\/broker\/zerodha(?:-kite-cli)?\/holdings$/, route => route.fulfill({ json: {
    broker: 'Zerodha', fetchedAt: '2026-11-30T10:00:00Z', cached: true,
    accountId: 'account-A', savedDates: [earlier], holdings: [{ ...holding, symbol: 'CURRENT' }],
  } }))
  await page.route('**/api/broker/portfolio/classifications', route => route.fulfill({ json: { instruments: {} } }))
  await page.route('**/api/broker/portfolio/snapshots/**', route => {
    const url = new URL(route.request().url())
    expect(url.pathname).toBe('/api/broker/portfolio/snapshots/' + earlier)
    expect(url.searchParams.get('accountId')).toBe('account-A')
    reads += 1
    return reads === 1 ? route.fulfill({ status: 503 }) : route.fulfill({ json: {
      fetchedAt: '2026-11-27T10:00:00Z', holdings: [{ ...holding, symbol: 'EARLIER' }],
    } })
  })
  await page.goto('/portfolio')
  const positions = page.getByRole('region', { name: 'Positions' })
  await expect(positions.getByText('CURRENT', { exact: true })).toBeVisible()
  await page.getByRole('button', { name: 'Filter', exact: true }).click()
  const dialog = page.getByRole('dialog', { name: 'Filter holdings' })
  const date = dialog.getByRole('combobox', { name: 'Snapshot' })
  await date.selectOption(earlier)
  expect(reads).toBe(0)
  await dialog.getByRole('button', { name: 'Apply filters' }).click()
  await expect(dialog.getByRole('alert')).toContainText('Could not load this snapshot')
  await expect(date).toHaveValue(earlier)
  await expect(positions.getByText('CURRENT', { exact: true })).toBeVisible()
  await dialog.getByRole('button', { name: 'Apply filters' }).click()
  await expect(dialog).not.toBeVisible()
  await expect(positions.getByText('EARLIER', { exact: true })).toBeVisible()
  expect(reads).toBe(2)
})

test('presets: create, update, cancel deletion, and delete a preset', async ({ page }) => {
  await page.goto('/strategies')
  const strategy = page.getByRole('button', { name: 'SMA crossover', exact: true })
  await strategy.click()
  const dialog = page.getByRole('dialog', { name: 'SMA crossover' })
  const preset = dialog.getByRole('combobox', { name: 'Preset', exact: true })
  const fast = dialog.getByRole('spinbutton', { name: /Fast average/ })
  const slow = dialog.getByRole('spinbutton', { name: /Slow average/ })
  const saveAs = dialog.getByRole('button', { name: 'Save as new preset' })
  const save = dialog.getByRole('button', { name: 'Save preset', exact: true })
  const update = dialog.getByRole('button', { name: 'Update preset' })
  const remove = dialog.getByRole('button', { name: /^Delete(?: preset)?$/ })
  const name = 'Customer acceptance preset'

  await expect(preset).toHaveValue('Defaults')
  await expect(remove).toHaveCount(0)
  await slow.fill('5')
  await fast.fill('6')
  await expect(saveAs).toBeDisabled()
  await fast.fill('3')
  await saveAs.click()
  await expect(save).toBeDisabled()
  await dialog.getByRole('textbox', { name: 'Preset name' }).fill(name)
  await save.click()
  await expect(preset).toHaveValue(name)

  await page.reload()
  await strategy.click()
  await preset.selectOption(name)
  await expect(fast).toHaveValue('3')
  await expect(slow).toHaveValue('5')
  await expect(update).toBeDisabled()
  await fast.fill('4')
  await update.click()
  await expect(update).toBeDisabled()

  await page.reload()
  await strategy.click()
  await preset.selectOption(name)
  await expect(fast).toHaveValue('4')
  page.once('dialog', confirmation => confirmation.dismiss())
  await remove.click()
  await expect(preset).toHaveValue(name)
  page.once('dialog', confirmation => confirmation.accept())
  await remove.click()
  await expect(preset).toHaveValue('Defaults')

  await page.reload()
  await strategy.click()
  await expect(preset.getByRole('option', { name, exact: true })).toHaveCount(0)
})
