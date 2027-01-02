export type ProviderSettings = {
  live: 'none' | 'upstox' | 'zerodha'
  historical: 'assigned' | 'zerodha' | 'upstox' | 'yfinance'
  yfinanceFallback: boolean
  broker: 'none' | 'zerodha'
}
