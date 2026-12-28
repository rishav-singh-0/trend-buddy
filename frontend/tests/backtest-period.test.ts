import { deepStrictEqual } from 'node:assert'
import { test } from 'node:test'
import { backtestPresetRange } from '../src/backtest-period.ts'

test('date presets end yesterday in IST, even when UTC is still the previous day', () => {
  const now = new Date('2026-12-28T19:00:00Z') // 00:30 IST on 29 December
  deepStrictEqual(backtestPresetRange(now, 7), { from: '2026-12-22', to: '2026-12-28' })
  deepStrictEqual(backtestPresetRange(now, 30), { from: '2026-11-29', to: '2026-12-28' })
  deepStrictEqual(backtestPresetRange(now, null), { from: '2025-12-29', to: '2026-12-28' })
})

test('presets roll back across the year boundary at midnight IST', () => {
  deepStrictEqual(backtestPresetRange(new Date('2026-12-31T18:30:00Z'), 7), {
    from: '2026-12-25', to: '2026-12-31',
  })
})

test('one-year preset handles a leap-day end date', () => {
  deepStrictEqual(backtestPresetRange(new Date('2024-03-01T03:00:00Z'), null), {
    from: '2023-03-01', to: '2024-02-29',
  })
})
