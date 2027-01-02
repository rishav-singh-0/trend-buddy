import { expect, test } from '@playwright/test'

test('provider connection: a real quote feed is eligible for paper deployment', async ({ page }) => {
  const symbol = process.env.E2E_CONNECTED_SYMBOL ?? 'INFY'
  const provider = process.env.E2E_CONNECTED_PROVIDER ?? 'Zerodha'
  await page.goto('/strategies')
  await page.getByRole('button', { name: 'SMA crossover', exact: true }).click()
  const strategy = page.getByRole('dialog', { name: 'SMA crossover' })
  await strategy.getByRole('checkbox', { name: symbol, exact: true }).check()
  await strategy.getByRole('link', { name: 'Continue to deploy' }).click()

  await expect(page.getByRole('heading', { name: 'Deployment review' })).toBeVisible()
  await expect(page.getByText(provider, { exact: false }).first()).toBeVisible()
  await expect(page.getByText('Waiting for fresh market data on confirmation', { exact: true })).toBeVisible()
  const tariff = page.getByRole('combobox', { name: 'Paper account tariff' })
  if (await tariff.isVisible()) await tariff.selectOption('none')
  await expect(page.getByRole('button', { name: 'Confirm paper deployment' })).toBeEnabled()
  // Stop at review: this check does not create a run or submit an order.
})
