import type { Run } from './backtests'

const dateKey = new Intl.DateTimeFormat('en-CA', {
  timeZone: 'Asia/Kolkata', year: 'numeric', month: '2-digit', day: '2-digit',
})
const monthLabel = new Intl.DateTimeFormat('en-IN', { timeZone: 'UTC', month: 'short', year: 'numeric' })
const weekLabel = new Intl.DateTimeFormat('en-IN', { timeZone: 'UTC', day: 'numeric', month: 'short' })
const annualScale = Math.sqrt(252)
export const rollingWindow = 20
const tailShare = 0.05
const mean = (values: number[]) => values.reduce((sum, value) => sum + value, 0) / values.length

type EquityPoint = { time: number; value: number }
type Episode = { peak: number; trough: number; depth: number; recovered?: number }

function drawdowns(equity: EquityPoint[]) {
  let peak = equity[0]
  let open: Episode | undefined
  const episodes: Episode[] = []
  const points = equity.map(({ time, value }) => {
    if (value >= peak.value) {
      if (open) episodes.push({ ...open, recovered: time })
      open = undefined
      peak = { time, value }
      return { time, value: 0 }
    }
    const depth = value / peak.value - 1
    if (!open || depth < open.depth) open = { peak: peak.time, trough: time, depth }
    return { time, value: depth }
  })
  if (open) episodes.push(open)
  return { points, episodes: episodes.sort((a, b) => a.depth - b.depth) }
}

function returnStats(returns: (number | null)[]) {
  const values = returns.filter(value => value !== null)
  if (!values.length || values.length !== returns.length) return null
  const average = mean(values)
  const deviation = values.length > 1 ? Math.sqrt(mean(values.map(value => (value - average) ** 2))) : null
  return {
    average,
    volatility: deviation === null ? null : deviation * annualScale,
    sharpe: deviation ? average / deviation * annualScale : null,
    positive: values.filter(value => value > 0).length / values.length,
  }
}

function periodReturns(sessions: { date: string; change: number | null }[], weekly: boolean) {
  const periods = new Map<string, number | null>()
  for (const { date, change } of sessions) {
    const first = new Date(date + 'T00:00:00Z')
    if (weekly) first.setUTCDate(first.getUTCDate() - (first.getUTCDay() + 6) % 7)
    else first.setUTCDate(1)
    const key = first.toISOString().slice(0, 10)
    const prior = periods.get(key)
    periods.set(key, change === null || prior === null ? null : (prior ?? 1) * (1 + change))
  }
  const label = weekly ? weekLabel : monthLabel
  return [...periods].map(([key, factor]) => ({
    key, label: label.format(new Date(key)), value: factor === null ? null : factor - 1,
  }))
}

export function backtestAnalytics(result: NonNullable<Run['result']>, startingCashPaise: number, from: string) {
  const startTime = Date.parse(from + 'T00:00:00+05:30') / 1000
  const equity = [{ time: startTime, value: startingCashPaise }, ...result.equity.map(point => ({
    time: point.time, value: point.strategyPaise,
  }))]
  const benchmark = result.benchmark ? [{ time: startTime, value: startingCashPaise }, ...result.equity.map(point => ({
    time: point.time, value: point.benchmarkPaise,
  }))] : []
  const sessions = equity.slice(1).map(({ time, value }, index) => ({
    time, date: dateKey.format(time * 1000), change: equity[index].value > 0 ? value / equity[index].value - 1 : null,
  }))
  const returns = sessions.map(session => session.change)
  const sorted = returns.filter(value => value !== null).sort((a, b) => a - b)
  const summary = returnStats(returns)
  const tail = sorted.slice(0, Math.ceil(sorted.length * tailShare))
  let streak = 0
  let longest = 0
  for (const change of returns) {
    streak = change !== null && change < 0 ? streak + 1 : 0
    longest = Math.max(longest, streak)
  }
  const rolling = sessions.slice(rollingWindow - 1).map(({ time }, index) => ({
    time, stats: returnStats(returns.slice(index, index + rollingWindow)),
  }))
  const horizons = [rollingWindow, 60, returns.length].map((count, index) => {
    const label = index === 2 ? 'Full period' : `${count} sessions`
    if (!count || count > returns.length) return { label }
    const window = equity.slice(-(count + 1))
    return {
      label,
      change: window[0].value > 0 ? window.at(-1)!.value / window[0].value - 1 : null,
      depth: drawdowns(window).episodes[0]?.depth ?? 0,
      volatility: returnStats(returns.slice(-count))?.volatility ?? null,
    }
  })

  let histogram: { low: number; high: number; count: number }[] = []
  if (summary) {
    const span = Math.max(Math.abs(sorted[0]), Math.abs(sorted.at(-1)!))
    if (span === 0) histogram = [{ low: 0, high: 0, count: sorted.length }]
    else {
      const binCount = 9
      const width = 2 * span / binCount
      histogram = Array.from({ length: binCount }, (_, index) => ({
        low: -span + index * width, high: -span + (index + 1) * width, count: 0,
      }))
      for (const change of sorted) {
        const index = Math.min(binCount - 1, Math.floor((change + span) / width))
        histogram[index].count++
      }
    }
  }

  return {
    equity, benchmark, risk: drawdowns(equity), rolling, horizons, summary, histogram,
    monthly: periodReturns(sessions, false), weekly: periodReturns(sessions, true).slice(-12),
    best: summary ? sorted.at(-1) : null, worst: summary ? sorted[0] : null,
    longest: summary ? longest : null, valueAtRisk: summary ? tail.at(-1) : null,
    expectedShortfall: summary ? mean(tail) : null,
  }
}
