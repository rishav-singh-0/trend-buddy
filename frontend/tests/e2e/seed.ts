import { expect, request, type FullConfig } from '@playwright/test'

export const firstDay = '2025-12-30'
export const secondDay = '2025-12-31'

export default async function seed(config: FullConfig) {
  const api = await request.newContext({ baseURL: config.projects[0].use.baseURL })
  try {
    await expect.poll(async () => {
      try {
        return (await api.get('/health/ready', { timeout: 2_000 })).ok()
      } catch {
        return false
      }
    }, { timeout: 60_000, message: 'The production build and fresh database must be ready' }).toBe(true)

    const settings = await api.get('/api/settings/providers')
    expect(settings.ok()).toBe(true)
    const saved = await api.put('/api/settings/providers', {
      data: { ...await settings.json(), yfinanceFallback: false },
    })
    expect(saved.ok()).toBe(true)

    for (const symbol of ['TITAN', 'INFY', 'TCS']) {
      const days = [
        ...['22', '23', '24', '25', '26', '27', '28', '29'].map(day => `2025-12-${day}`),
        firstDay, secondDay,
      ].map(sessionDate => ({
        sessionDate,
        kind: ['2025-12-25', '2025-12-27', '2025-12-28'].includes(sessionDate) ? 'closed' : 'regular',
      }))
      const sessions = days.filter(day => day.kind === 'regular').map(({ sessionDate }) => {
        const openTime = Date.parse(sessionDate + 'T09:15:00+05:30') / 1000
        const count = symbol === 'TCS' && sessionDate === secondDay ? 0 : 375
        const candles = Array.from({ length: count }, (_, index) => {
          const price = symbol === 'TCS' ? 100 : ([100, 99, 103, 104][index] ?? 105)
          return { time: openTime + index * 60, open: price, high: price, low: price, close: price, volume: 1_000 }
        })
        return { sessionDate, candles }
      })
      const response = await api.post('/api/market-data/snapshots?assignHistory=true', {
        data: {
          symbol, venue: 'NSE', interval: '1m', source: 'Acceptance test candles',
          adjustmentPolicy: 'raw', sessionKind: 'regular', sessions,
          calendar: { source: 'Acceptance exchange calendar', days },
          instrument: { tickSize: '0.05', lotSize: 1 },
        },
      })
      expect(response.ok(), `Import ${symbol}: ${await response.text()}`).toBe(true)
    }
  } finally {
    await api.dispose()
  }
}
