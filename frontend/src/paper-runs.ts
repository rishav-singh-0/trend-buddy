export type RunStatus = 'running' | 'paused' | 'closing' | 'softClosed' | 'squaredOff'
export type FeedStatus = 'available' | 'interrupted' | 'awaitingReview' | 'exhausted' | 'waitingForMarket' | 'waitingForData'
export type PlaybackStatus = 'ready' | 'available' | 'interrupted' | 'exhausted'

export function isActive<T extends { status: RunStatus }>(
  run: T,
): run is T & { status: 'running' | 'paused' | 'closing' } {
  const { status } = run
  return status === 'running' || status === 'paused' || status === 'closing'
}

export function needsFeedReview(run: { status: RunStatus; feedStatus: FeedStatus }) {
  return isActive(run) && (run.feedStatus === 'interrupted' || run.feedStatus === 'awaitingReview')
}

export type OrderType = 'market' | 'limit' | 'stopLimit' | 'stopMarket'
export type Execution = { type: OrderType; limitPaise?: number; triggerPaise?: number }
export const orderTypes: Record<OrderType, string> = {
  market: 'Market', limit: 'Limit', stopLimit: 'Stop-loss limit', stopMarket: 'Stop-loss market',
}

export type PaperOrder = {
  id: number
  side: string
  status: string
  requestedShares: number
  filledShares: number
  canceledShares: number
  reservedPaise: number
  execution?: Execution
  fills: { shares: number; pricePaise: number; chargesPaise: number; quoteTime: string }[]
}

export type OrderRun = { id: number; strategy: string; instrument: string; orders: PaperOrder[] }

export type DashboardRun = OrderRun & {
  status: RunStatus
  feedStatus: FeedStatus
  allocationPaise: number
  availablePaise: number
  blockedPaise: number
  realizedPnlPaise: number
  unrealizedPnlPaise: number
  events: { kind: string }[]
}

export type PaperRunsResponse = { runs: DashboardRun[]; playback: { status: PlaybackStatus } }

export function paperDate(timestamp: string) {
  return new Intl.DateTimeFormat('en-CA', {
    timeZone: 'Asia/Kolkata', year: 'numeric', month: '2-digit', day: '2-digit',
  }).format(new Date(timestamp))
}

export const paperTime = new Intl.DateTimeFormat('en-IN', {
  timeZone: 'Asia/Kolkata', hour: '2-digit', minute: '2-digit', hourCycle: 'h23',
})
export const paperMoney = new Intl.NumberFormat('en-IN', { style: 'currency', currency: 'INR' })
export const strategyLabels: Record<string, string> = {
  'recorded-infosys-entry-v1': 'Infosys recorded entry v1',
  'recorded-infosys-entry-v2': 'Infosys recorded entry v2',
}
