export interface SnapshotCatalogEntry {
  symbol: string
  source: string
  adjustmentPolicy: string
  revision: string
  firstDate: string
  lastDate: string
  backtestSource: boolean
  sessionDates?: string[]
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

export function marketMinuteRange(first: number, last: number) {
  const day = marketCalendar.format(first * 1000)
  const start = `${day}, ${marketTime(first)}`
  if (first === last) return start
  const lastDay = marketCalendar.format(last * 1000)
  return `${start} – ${lastDay === day ? '' : lastDay + ', '}${marketTime(last)}`
}
