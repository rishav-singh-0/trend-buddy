import { strictEqual } from 'node:assert'
import { test } from 'node:test'
import { marketMinuteRange } from '../src/market-data.ts'

test('missing candle details show the exchange time and omit a repeated endpoint', () => {
  const first = Date.parse('2026-12-07T05:13:00Z') / 1000
  strictEqual(marketMinuteRange(first, first), '7 Dec 2026, 10:43')
  strictEqual(marketMinuteRange(first, first + 120), '7 Dec 2026, 10:43 – 10:45')
})
