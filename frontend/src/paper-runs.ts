export type RunStatus = 'running' | 'paused' | 'closing' | 'softClosed' | 'squaredOff'
export type FeedStatus = 'available' | 'interrupted' | 'awaitingReview' | 'exhausted'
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
