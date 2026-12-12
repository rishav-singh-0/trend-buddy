export interface Candle {
  time: number
  open: number
  high: number
  low: number
  close: number
  volume: number
}

export interface Snapshot {
  symbol: string
  venue: string
  currency: string
  interval: '1m'
  source: string
  revision: string
  adjustmentPolicy: string
  sessionDate: string
  expectedCount: number
  observedCount: number
  candles: Candle[]
  gaps?: { first: number; last: number; count: number }[]
}

export type SnapshotState =
  | { kind: 'loading' }
  | { kind: 'unavailable'; reason: string }
  | { kind: 'error' }
  | { kind: 'signed-out' }
  | { kind: 'ready'; snapshot: Snapshot }

export const SECONDS_PER_MINUTE = 60

const marketClock = new Intl.DateTimeFormat('en-IN', {
  timeZone: 'Asia/Kolkata',
  hour: '2-digit',
  minute: '2-digit',
  hourCycle: 'h23',
})

const marketCalendar = new Intl.DateTimeFormat('en-GB', {
  timeZone: 'Asia/Kolkata',
  day: 'numeric',
  month: 'short',
  year: 'numeric',
})

export function marketTime(time: number) {
  return marketClock.format(time * 1000)
}

export function marketDate(sessionDate: string) {
  return marketCalendar.format(new Date(`${sessionDate}T00:00:00+05:30`))
}

export function candleGaps(candles: Candle[]) {
  const gaps: { first: number; last: number; count: number }[] = []

  for (let index = 1; index < candles.length; index += 1) {
    const first = candles[index - 1].time + SECONDS_PER_MINUTE
    const last = candles[index].time - SECONDS_PER_MINUTE
    if (first <= last) gaps.push({ first, last, count: (last - first) / SECONDS_PER_MINUTE + 1 })
  }

  return gaps
}

export async function loadSnapshot(signal: AbortSignal, revision?: string): Promise<SnapshotState> {
  const endpoint = revision
    ? `/api/market-data/snapshots/${encodeURIComponent(revision)}`
    : '/api/market-data/infosys'
  const response = await fetch(endpoint, { signal })

  if (response.status === 401) return { kind: 'signed-out' }
  if (response.status === 404) {
    return { kind: 'unavailable', reason: 'The selected snapshot is unavailable.' }
  }
  if (response.status === 503) {
    return { kind: 'unavailable', reason: 'The market data store is currently unavailable.' }
  }
  if (!response.ok) return { kind: 'error' }

  const snapshot: Snapshot = await response.json()
  if (
    snapshot.interval !== '1m' ||
    !/^\d{4}-\d{2}-\d{2}$/.test(snapshot.sessionDate) ||
    !Array.isArray(snapshot.candles) ||
    snapshot.candles.length !== snapshot.observedCount
  ) {
    return { kind: 'error' }
  }
  return { kind: 'ready', snapshot }
}
