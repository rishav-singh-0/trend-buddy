import { expect, test } from '@playwright/test'

const pages = [
  { name: 'Dashboard', path: '/', content: 'Recent backtests' },
  { name: 'Portfolio', path: '/portfolio', content: 'Holdings breakdown' },
  { name: 'Strategies', path: '/strategies', content: 'Strategies' },
  { name: 'Backtests', path: '/backtests', content: 'Run history' },
  { name: 'Deploy', path: '/deploy', content: 'Deploy' },
  { name: 'Market Data', path: '/market-data', content: 'Import candles' },
]

for (const { name, path, content } of pages) {
  test(`workspace: ${name} opens and survives reload`, async ({ page }) => {
    await page.goto('/')
    if (name === 'Market Data') {
      // This is currently a standalone destination rather than a sidebar entry.
      await page.goto(path)
    } else {
      await page.getByRole('link', { name, exact: true }).click()
    }
    const heading = page.getByRole('heading', { name: content, exact: true })
    await expect(heading).toBeVisible()
    await page.reload()
    await expect(heading).toBeVisible()
    await expect(page.getByRole('alert')).toHaveCount(0)
  })
}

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
