import type { UTCTimestamp } from 'lightweight-charts'

export const strategy = 'Moving-average crossover'
export const instrument = 'INFY'
export const version = 'Example v1'
export const date = '27 Nov 2026'

export const clock = new Intl.DateTimeFormat('en-IN', {
  timeZone: 'Asia/Kolkata',
  hour: '2-digit',
  minute: '2-digit',
  hourCycle: 'h23',
})

const start = Date.parse('2026-11-27T09:15:00+05:30') / 1000

// shortcut: illustrative prices and recorded decisions until the saved-run API serves a real trace.
export const candles = [
  { open: 99, high: 100, low: 98, close: 99, volume: 120, fast: 99, slow: 100, decision: 'Hold', reason: 'The fast average is below the slow average.' },
  { open: 99, high: 101, low: 98, close: 100, volume: 155, fast: 100, slow: 99.5, decision: 'Buy', reason: 'The fast average crosses above the slow average.' },
  { open: 103, high: 104, low: 101, close: 102, volume: 180, fast: 102, slow: 100.5, decision: 'Hold', reason: 'The fast average remains above the slow average.' },
  { open: 102, high: 104, low: 102, close: 104, volume: 140, fast: 104, slow: 102, decision: 'Hold', reason: 'The fast average remains above the slow average.' },
].map((candle, index) => ({
  ...candle,
  time: (start + index * 60) as UTCTimestamp,
}))

export const entry = {
  signalCandle: candles[1].time,
  executionCandle: candles[2].time,
  quantity: 1,
  price: candles[2].open,
}

export function candleTime(time: UTCTimestamp) {
  return clock.format(time * 1000)
}

export const rupees = new Intl.NumberFormat('en-IN', {
  style: 'currency',
  currency: 'INR',
})
