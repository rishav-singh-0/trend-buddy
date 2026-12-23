import { deepStrictEqual, strictEqual, ok } from 'node:assert'
import { test } from 'node:test'
import { backtestAnalytics, rollingWindow } from '../src/backtest-analytics.ts'
import { candleInterval, type Coverage, type Run } from '../src/backtests.ts'

function report(equities: number[], from = '2025-01-30') {
  const start = Date.parse(from + 'T15:30:00+05:30') / 1000
  const metrics = { finalEquityPaise: equities.at(-1) ?? 100, pnlPaise: 0, returnPct: 0, drawdownPct: 0 }
  const result: NonNullable<Run['result']> = {
    model: 'test', eventCount: 0, strategy: metrics, benchmark: metrics, coverage: [],
    wins: { strategy: 0, strategyClosed: 0, all: 0, allClosed: 0 },
    equity: equities.map((strategyPaise, index) => ({ time: start + index * 86400, strategyPaise, benchmarkPaise: 100 })),
  }
  return backtestAnalytics(result, 100, from)
}

test('groups and compounds returns and distinguishes recovered and open drawdowns', () => {
  const stats = report([110, 88, 110, 99])
  deepStrictEqual(stats.monthly.map(month => month.key), ['2025-01-01', '2025-02-01'])
  ok(Math.abs(stats.monthly[0].value! + 0.12) < 1e-12)
  ok(Math.abs(stats.monthly[1].value! - 0.125) < 1e-12)
  strictEqual(stats.risk.episodes[0].recovered, stats.equity[3].time)
  strictEqual(stats.risk.episodes[1].recovered, undefined)
  strictEqual(stats.histogram.reduce((sum, bin) => sum + bin.count, 0), 4)
  strictEqual(stats.rolling.length, 0)
})

test('handles empty, flat and zero-equity runs without fabricating risk values', () => {
  strictEqual(report([]).summary, null)
  const flat = report(Array(rollingWindow).fill(100))
  strictEqual(flat.rolling.length, 1)
  strictEqual(flat.rolling[0].stats?.sharpe, null)
  strictEqual(flat.rolling[0].stats?.volatility, 0)
  deepStrictEqual(flat.histogram, [{ low: 0, high: 0, count: rollingWindow }])
  strictEqual(report([0, 0]).summary, null)
})

test('labels the candle interval only when the pinned coverage agrees', () => {
  const stock: Coverage = {
    symbol: 'TITAN', expected: 5, observed: 4, missing: 1, source: 'test', adjustment: 'none', calendar: 'test',
    sessionWindows: [{ start: 60, end: 360 }], gaps: [{ first: 120, last: 120, count: 1 }],
  }
  strictEqual(candleInterval([stock]), '1m')
  strictEqual(candleInterval([{ ...stock, sessionWindows: undefined }]), undefined)
  strictEqual(candleInterval([stock, { ...stock, expected: 1 }]), undefined)
})
