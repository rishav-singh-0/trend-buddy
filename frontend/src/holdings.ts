export const assets = { equity: 'Equity', debt: 'Debt', fund: 'Mutual funds', cash: 'Cash', unknown: 'Unclassified' }
export const horizons = { all: 'All terms', long: 'Long term', mid: 'Mid term', short: 'Short term', untagged: 'Untagged' }
export type Asset = keyof typeof assets
export type Horizon = keyof typeof horizons
export type Holding = {
  asset: Asset
  horizon: Exclude<Horizon, 'all'>
  symbol: string
  name?: string
  listedFund?: boolean
  invested: number
  current: number
  cap?: string
  sector?: string
  constituents?: { symbol: string; weight: number; cap?: string; sector?: string }[]
}
export type PortfolioSnapshot = { date: string; holdings: Holding[] }
export type Filters = { date: string; assets: Asset[]; horizon: Horizon }
export type Basis = 'current' | 'invested'

export type BrokerHolding = {
  isin: string
  exchange: string
  symbol: string
  quantity: number
  t1Quantity: number
  usedQuantity: number
  collateralQuantity?: number
  mtf?: { quantity: number; used_quantity: number } | null
  coinFund?: boolean
  fundName?: string | null
  averagePrice: number
  lastPrice: number
}

export function brokerHoldingQuantity(row: BrokerHolding) {
  const financed = row.mtf ? row.mtf.quantity - row.mtf.used_quantity : 0
  return row.quantity + row.t1Quantity - row.usedQuantity + (row.collateralQuantity ?? 0) + financed
}

const sum = (values: number[]) => values.reduce((total, value) => total + value, 0)

export function holdingsView(snapshot: PortfolioSnapshot | undefined, filters: Filters, basis: Basis, lookThrough: boolean) {
  const rows = (snapshot?.holdings ?? []).filter(row =>
    filters.assets.includes(row.asset) && (filters.horizon === 'all' || row.horizon === filters.horizon))
  const exposure = new Map<string, { symbol: string; value: number; cap: string; sector: string }>()
  function add(symbol: string, value: number, cap?: string, sector?: string) {
    if (value <= 0) return
    const previous = exposure.get(symbol)
    exposure.set(symbol, {
      symbol, value: (previous?.value ?? 0) + value,
      cap: cap ?? previous?.cap ?? 'Unclassified', sector: sector ?? previous?.sector ?? 'Unclassified',
    })
  }
  for (const holding of rows) {
    if (holding.asset === 'equity') add(holding.symbol, holding[basis], holding.cap, holding.sector)
    if (lookThrough && holding.asset === 'fund') {
      for (const stock of holding.constituents ?? []) add(stock.symbol, holding[basis] * stock.weight, stock.cap, stock.sector)
    }
  }
  const stocks = [...exposure.values()].sort((a, b) => b.value - a.value)
  const sectors = new Map<string, number>()
  for (const stock of stocks) sectors.set(stock.sector, (sectors.get(stock.sector) ?? 0) + stock.value)
  const positions = rows.map(row => row[basis]).sort((a, b) => b - a)
  return {
    rows, count: rows.length, total: sum(positions), stockTotal: sum(stocks.map(stock => stock.value)), stocks,
    sectors: [...sectors].sort((a, b) => b[1] - a[1]),
    allocation: (Object.keys(assets) as Asset[]).map(asset =>
      [assets[asset], sum(rows.filter(row => row.asset === asset).map(row => row[basis]))] as const),
    largest: positions[0] ?? 0, topFive: sum(positions.slice(0, 5)), hasFunds: rows.some(row => row.asset === 'fund'),
    hasFundWeights: rows.some(row => row.asset === 'fund' && row.constituents?.length),
    hasUnclassifiedExposure: rows.some(row => row.asset === 'unknown' && row[basis] > 0),
  }
}
