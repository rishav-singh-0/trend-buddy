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
  gaps: { first: number; last: number; count: number }[]
}

export type SnapshotState =
  | { kind: 'loading' }
  | { kind: 'unavailable'; reason: string }
  | { kind: 'error' }
  | { kind: 'signed-out' }
  | { kind: 'ready'; snapshot: Snapshot }

export const SECONDS_PER_MINUTE = 60

export const exampleRevision = '26d9d4fcc827a2fbf67f14b69d70f9eff7d88529708e908db509de1b982c73ff'
export const exampleSessionDate = '2025-12-31'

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

export function replaySelectionIssue(snapshot: Snapshot) {
  if (snapshot.expectedCount !== 375 || snapshot.currency !== 'INR') {
    return 'Choose a full regular NSE equity session priced in INR.'
  }
  if (snapshot.observedCount === 0) return 'This session has no candles. Choose another session or revision.'
  return ''
}

export async function loadSnapshot(
  signal: AbortSignal,
  revision = exampleRevision,
  sessionDate = revision.toLowerCase() === exampleRevision ? exampleSessionDate : undefined,
): Promise<SnapshotState> {
  const path = `/api/market-data/snapshots/${encodeURIComponent(revision)}`
  const query = sessionDate === undefined ? '' : `?${new URLSearchParams({ sessionDate })}`
  const endpoint = path + query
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
    !Array.isArray(snapshot.gaps) ||
    snapshot.candles.length !== snapshot.observedCount
  ) {
    return { kind: 'error' }
  }
  return { kind: 'ready', snapshot }
}
