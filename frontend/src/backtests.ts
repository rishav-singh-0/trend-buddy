import type { Parameters } from './strategy-settings'

export type Costs = { chargePaise: number; slippagePaise: number }
export type Input = {
  strategy: string
  version: number
  parameters: Parameters
  stocks: { symbol: string; revision: string }[]
  from: string
  to: string
  startingCashPaise: number
  costs: Costs
}
export type Metrics = { finalEquityPaise: number; pnlPaise: number; returnPct: number; drawdownPct: number }
export type Coverage = {
  symbol: string; expected: number; observed: number; missing: number
  source: string; adjustment: string; calendar: string
  sessionWindows?: { start: number; end: number }[]
  gaps: { first: number; last: number; count: number }[]
}
export type Run = {
  id: number
  status: 'queued' | 'running' | 'completed' | 'failed'
  createdAt: string
  inputs: Input
  build: string
  error?: string
  result?: {
    model: string; eventCount: number; strategy: Metrics; benchmark: Metrics
    coverage: Coverage[]
    wins: { strategy: number; strategyClosed: number; all: number; allClosed: number }
    equity: { time: number; strategyPaise: number; benchmarkPaise: number }[]
  }
}
export type EventRow = { seq: number; event: { time: number; decision: { symbol: string; type: string; [key: string]: unknown } } }
export type Capabilities = { versions: { strategy: string; version: number }[]; maxCostPaise: number }

export async function backtestRequest<T>(path: string, signal: AbortSignal, onSignedOut: () => void, init?: RequestInit): Promise<T> {
  const response = await fetch('/api/backtests' + path, { cache: 'no-store', ...init, signal })
  if (response.status === 401) onSignedOut()
  const result = await response.json().catch(() => null)
  if (!response.ok) throw new Error(result?.error ?? 'Backtest request failed.')
  return result as T
}

const money = new Intl.NumberFormat('en-IN', { style: 'currency', currency: 'INR' })
export const inr = (paise: number) => money.format(paise / 100)
export const runUrl = (id: number) => '/backtests/stats?run=' + id

export function candleInterval(coverage: Coverage[]) {
  const intervals = coverage.map(stock => stock.expected && stock.sessionWindows?.length
    ? stock.sessionWindows.reduce((total, window) => total + window.end - window.start, 0) / stock.expected
    : undefined)
  const [seconds] = intervals
  if (!seconds || !Number.isInteger(seconds) || intervals.some(interval => interval !== seconds)) return
  return seconds % 60 === 0 ? `${seconds / 60}m` : `${seconds}s`
}
export const dateTime = (seconds: number) => new Intl.DateTimeFormat('en-IN', {
  dateStyle: 'medium', timeStyle: 'short', timeZone: 'Asia/Kolkata',
}).format(seconds * 1000)

export function setupUrl(input: Input) {
  return '/backtests/setup?' + new URLSearchParams({
    strategy: input.strategy, version: String(input.version), symbols: input.stocks.map(stock => stock.symbol).join(','),
    parameters: JSON.stringify(input.parameters), revisions: JSON.stringify(input.stocks.map(stock => stock.revision)),
    sessionDate: input.from, endSessionDate: input.to, amount: String(input.startingCashPaise / 100),
    charge: String(input.costs.chargePaise / 100), slippage: String(input.costs.slippagePaise / 100),
  })
}
