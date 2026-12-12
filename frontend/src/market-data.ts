export interface Candle {
  time: number
  open: number
  high: number
  low: number
  close: number
  volume: number
}

export interface SnapshotCatalogEntry {
  symbol: string
  source: string
  adjustmentPolicy: string
  revision: string
  firstDate: string
  lastDate: string
  sessionDates?: string[]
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
  range?: {
    calendarId: string
    calendarSource?: string
    days: { sessionDate: string; startsAt: string | null; endsAt: string | null }[]
  }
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

export interface WorkspaceExample {
  strategy: string
  symbol: string
  revision: string
  sessionDate: string
  endSessionDate?: string
}

export const workspaceExamplePath = '/api/workspace/example'

export async function loadWorkspaceExample(signal: AbortSignal, onSignedOut?: () => void): Promise<WorkspaceExample> {
  const response = await fetch(workspaceExamplePath, { signal, cache: 'no-store' })
  if (response.status === 401) onSignedOut?.()
  if (!response.ok) throw new Error('The workspace example is unavailable.')
  return response.json()
}

export function exampleQuery(example: WorkspaceExample, query = new URLSearchParams()) {
  const { symbol, revision, sessionDate, endSessionDate } = example
  for (const [key, value] of Object.entries({ symbol, revision, sessionDate })) {
    query.set(key, value)
  }
  if (endSessionDate) query.set('endSessionDate', endSessionDate)
  else query.delete('endSessionDate')
  return query
}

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

export function marketDateRange(first: string, last = first) {
  return first === last ? marketDate(first) : `${marketDate(first)} to ${marketDate(last)}`
}

export function marketDateTime(time: number) {
  return `${marketCalendar.format(time * 1000)} · ${marketTime(time)} IST`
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
  revision: string,
  sessionDate?: string,
): Promise<SnapshotState> {
  const path = `/api/market-data/snapshots/${encodeURIComponent(revision)}`
  const query = sessionDate === undefined ? '' : `?${new URLSearchParams({ sessionDate })}`
  const endpoint = path + query
  const response = await fetch(endpoint, { signal, cache: 'no-store' })

  if (response.status === 401) return { kind: 'signed-out' }
  if (response.status === 400 || response.status === 404) {
    const body = await response.json().catch(() => null) as { error?: string } | null
    return { kind: 'unavailable', reason: body?.error ?? 'The selected snapshot is unavailable.' }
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
