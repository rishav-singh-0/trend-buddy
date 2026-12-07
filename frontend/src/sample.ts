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
const signalIndex = 1

// shortcut: illustrative prices and recorded decisions until the saved-run API serves a real trace.
// Each row gives O/H/L/C, volume, and the recorded 2- and 4-candle averages.
export const candles = [
  [99, 100, 98, 99, 120, 98.5, 99.5],
  [99, 101, 98, 100, 155, 99.5, 99.25],
  [103, 104, 101, 102, 180, 101, 99.75],
  [102, 104, 102, 104, 140, 103, 101.25],
  [104, 105, 103, 104, 132, 104, 102.5],
  [104, 106, 104, 106, 212, 105, 104],
  [106, 107, 105, 105.5, 169, 105.75, 104.875],
  [105.5, 107, 105, 106.5, 153, 106, 105.5],
  [106.5, 108, 106, 107.5, 195, 107, 106.375],
  [107.5, 108, 106, 107, 127, 107.25, 106.625],
  [107, 109, 107, 108.5, 173, 107.75, 107.375],
  [108.5, 110, 108, 109, 234, 108.75, 108],
  [109, 110, 108, 109, 171, 109, 108.375],
  [109, 111, 109, 110.5, 198, 109.75, 109.25],
  [110.5, 112, 110, 111.5, 242, 111, 110],
  [111.5, 113, 111, 112, 206, 111.75, 110.75],
  [112, 113, 111, 111.5, 147, 111.75, 111.375],
  [111.5, 113, 111, 112.5, 159, 112, 111.875],
  [112.5, 114, 112, 113, 204, 112.75, 112.25],
  [113, 115, 112, 114, 218, 113.5, 112.75],
].map(([open, high, low, close, volume, fast, slow], index) => ({
  open, high, low, close, volume, fast, slow,
  time: start + index * 60,
  decision: index === signalIndex ? 'Buy' : 'Hold',
  reason: index === signalIndex ? 'The fast average crosses above the slow average.'
    : fast < slow ? 'The fast average is below the slow average.'
    : 'The fast average remains above the slow average.',
}))

export const entry = {
  signalCandle: candles[signalIndex].time,
  executionCandle: candles[signalIndex + 1].time,
  quantity: 1,
  price: candles[signalIndex + 1].open,
}

export function candleTime(time: number) {
  return clock.format(time * 1000)
}

export const rupees = new Intl.NumberFormat('en-IN', {
  style: 'currency',
  currency: 'INR',
})
