const exchangeDate = new Intl.DateTimeFormat('en-CA', {
  timeZone: 'Asia/Kolkata', year: 'numeric', month: '2-digit', day: '2-digit',
})

export const backtestCalendarDate = (now: Date) => exchangeDate.format(now)

export function backtestPresetRange(now: Date, days: number | null) {
  const start = new Date(backtestCalendarDate(now) + 'T12:00:00Z')
  start.setUTCDate(start.getUTCDate() - 1)
  const to = start.toISOString().slice(0, 10)
  if (days === null) {
    const month = start.getUTCMonth()
    start.setUTCFullYear(start.getUTCFullYear() - 1)
    if (start.getUTCMonth() !== month) start.setUTCDate(0)
    start.setUTCDate(start.getUTCDate() + 1)
  } else {
    start.setUTCDate(start.getUTCDate() - days + 1)
  }
  return { from: start.toISOString().slice(0, 10), to }
}
