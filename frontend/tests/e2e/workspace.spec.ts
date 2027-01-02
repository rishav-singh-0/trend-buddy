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

test('workspace: Deploy refreshes live paper runs and loads older orders', async ({ page }) => {
  await page.clock.install()
  const account = { cashPaise: 100000, blockedPaise: 0, availablePaise: 100000 }
  const playback = { status: 'ready', cursor: 0, frameCount: 0 }
  const run = {
    id: 42, strategy: 'recorded-infosys-entry-v1', instrument: 'INFY.NSE',
    status: 'running', incoming: true, strategyActive: true, orders: [], events: [],
  }
  let marketOpen = false
  let interrupted = false
  let overviewReads = 0
  await page.route(/\/api\/paper-runs(?:\?.*)?$/, route => {
    const before = new URL(route.request().url()).searchParams.get('before')
    if (before) {
      expect(before).toBe('42')
      return route.fulfill({ json: {
        account, playback, olderBefore: null,
        runs: [{
          ...run, id: 7, status: 'squaredOff', strategyActive: false, feedStatus: 'exhausted',
          orders: [{ id: 9, side: 'buy', status: 'filled', requestedShares: 1, fills: [], filledShares: 1 }],
        }],
      } })
    }
    overviewReads++
    return route.fulfill({ json: {
      account, playback, olderBefore: 42,
      runs: [{ ...run, feedStatus: interrupted ? 'interrupted' : marketOpen ? 'available' : 'waitingForMarket' }],
    } })
  })
  await page.goto('/deploy')
  const deploy = page.getByRole('main')
  await expect(deploy.getByText('Waiting for market open').first()).toBeVisible()
  expect(overviewReads).toBe(1)
  marketOpen = true
  await page.clock.runFor(4000)
  await expect(deploy.getByText('Waiting for market open')).toHaveCount(0)
  interrupted = true
  await page.clock.runFor(4000)
  await page.getByRole('button', { name: 'Notifications, 1 unread' }).click()
  await expect(page.getByText('Paper run #42 needs review')).toBeVisible()
  await page.getByRole('button', { name: 'Notifications, 1 unread' }).click()

  await deploy.getByRole('button', { name: /All shown/ }).click()
  await deploy.getByRole('button', { name: 'Load older runs' }).click()
  await expect(deploy.getByRole('link', { name: /Run #7/ })).toBeVisible()
  await expect(deploy.getByRole('button', { name: /All deployments/ })).toBeVisible()
  await deploy.getByRole('tab', { name: 'Orderbook' }).click()
  await expect(deploy.getByRole('link', { name: 'Open order #9 in run #7' })).toBeVisible()
})

test('workspace: a completed soft close stops refreshing even while playback is available', async ({ page }) => {
  await page.clock.install()
  let reads = 0
  await page.route('**/api/paper-runs', route => {
    reads++
    return route.fulfill({ json: {
      account: { cashPaise: 100000, blockedPaise: 0, availablePaise: 100000 },
      playback: { status: 'available', cursor: 1, frameCount: 10 },
      runs: [{
        id: 42, strategy: 'recorded-infosys-entry-v1', instrument: 'INFY.NSE',
        status: 'softClosed', feedStatus: 'available', positionShares: 2, blockedPaise: 0,
        orders: [], events: [],
      }],
    } })
  })
  await page.goto('/deploy/runs/42/close?action=softClose')
  await expect(page.getByText('Soft close complete. 2 shares retained.')).toBeVisible()
  await page.clock.runFor(5000)
  expect(reads).toBe(1)
  await page.goto('/deploy/runs/42/close?action=squareOff')
  await expect(page.getByText('Reviewing square-off of retained shares.')).toBeVisible()
  const refreshed = page.waitForResponse('**/api/paper-runs')
  await page.clock.runFor(1000)
  await refreshed
  expect(reads).toBe(3)
})

test('workspace: Dashboard shares paper runs with notifications and requests five backtests', async ({ page }) => {
  let paperRequests = 0
  await page.route('**/api/paper-runs', route => {
    paperRequests++
    if (paperRequests === 1) return route.fulfill({ status: 502 })
    return route.fulfill({ json: {
      playback: { status: 'interrupted' },
      runs: [{
        id: 42, strategy: 'recorded-infosys-entry-v1', instrument: 'INFY.NSE',
        status: 'running', feedStatus: 'interrupted', orders: [], events: [],
        allocationPaise: 100000, availablePaise: 100000, blockedPaise: 0,
        realizedPnlPaise: 0, unrealizedPnlPaise: 0,
      }],
    } })
  })
  await page.route('**/api/settings/providers', route => route.fulfill({ status: 502 }))
  await page.route('**/api/broker/zerodha/holdings', route => route.fulfill({ json: {
    broker: 'Zerodha', fetchedAt: '2026-11-30T10:00:00Z', cached: false, holdings: [],
  } }))
  await page.route('**/api/broker/portfolio/classifications', route => route.fulfill({ json: { instruments: {} } }))

  const list = page.waitForResponse(response => new URL(response.url()).pathname === '/api/backtests')
  await page.goto('/')
  expect(new URL((await list).url()).searchParams.get('limit')).toBe('5')
  await expect(page.getByText('Portfolio totals ·', { exact: false })).toBeVisible()
  await expect(page.getByText('Paper runs are unavailable.')).toBeVisible()
  expect(paperRequests).toBe(1)
  await page.getByRole('button', { name: 'Notifications', exact: true }).click()
  await expect(page.getByText('Notifications are unavailable.')).toBeVisible()
  const notifications = page.getByRole('region', { name: 'Notifications' })
  await notifications.getByRole('button', { name: 'Retry' }).click()
  await expect(notifications.getByText('Paper run #42 needs review')).toBeVisible()
  await expect(page.getByRole('link', { name: 'Infosys recorded entry v1' })).toBeVisible()
  expect(paperRequests).toBe(2)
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
