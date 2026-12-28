export type ProviderSettings = {
  live: 'none' | 'upstox' | 'zerodha' | 'zerodhaKiteCli'
  historical: 'assigned' | 'zerodha' | 'upstox' | 'yfinance' | 'zerodhaKiteCli'
  yfinanceFallback: boolean
  broker: 'none' | 'zerodha' | 'zerodhaKiteCli'
}
