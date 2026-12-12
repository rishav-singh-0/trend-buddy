import type { CompiledBuild } from './replay-settings'

export type CostProfile = {
  id: number
  name: string
  model: string
  chargePaise: number
  slippagePaise: number
}

export function costProfileLabel(profile?: CostProfile) {
  return profile ? `${profile.name} (#${profile.id})` : 'Zero simulated costs'
}

export type ReplaySummary = {
  id: number
  costProfile?: CostProfile
  compiledBuild?: CompiledBuild
  engineVersion?: number
  strategy: string
  revision: string | null
  symbol?: string | null
  venue?: string | null
  currency?: string | null
  interval?: string | null
  source?: string | null
  adjustmentPolicy?: string | null
  seriesId?: number
  startTime?: string
  endTime?: string
  resumeIssue?: string
  sessionDate: string
  endSessionDate?: string
  calendarId?: string
  observedCount?: number
  stockPool?: { symbol: string; revision: string; source: string; adjustmentPolicy: string; observedCount: number }[]
  status: 'ready' | 'running' | 'completed'
  cursor: number
  totalSteps: number
  config: { fastPeriod: number; slowPeriod: number }
}

type Fill = {
  type: 'fill'
  side: 'buy' | 'sell'
  shares: number
  pricePaise: number
  chargesPaise: number
  slippagePaise: number
  cutoff: boolean
}
type ReplayCandle = { openPaise: number; closePaise: number }
type ReplayEvent = Fill | { type: 'hold' | 'skipped' | 'signal' | 'intent' | 'openingMissed' }

export type ReplayResult = ReplaySummary & {
  initialCashPaise: number
  chargePaise: number
  slippagePaise: number
  frames: {
    candle: ReplayCandle | null
    equityPaise: number
    events: ReplayEvent[]
    stockPool?: {
      stocks: { symbol: string; candle: ReplayCandle | null; shares: number }[]
      events: (ReplayEvent & { symbol: string })[]
    }
  }[]
}

export function costModelLabel(run: ReplayResult) {
  return run.costProfile?.model
    ?? (run.chargePaise === 0 && run.slippagePaise === 0 ? 'Zero simulated costs' : 'Legacy settings')
}

function drawdownAtCloses(startingEquity: number, closingEquities: number[]) {
  let peak = startingEquity
  let amount = 0
  let rate = 0
  for (const equity of closingEquities) {
    peak = Math.max(peak, equity)
    const decline = peak - equity
    amount = Math.max(amount, decline)
    if (peak > 0) rate = Math.max(rate, decline / peak)
  }
  return {
    drawdownPaise: closingEquities.length ? amount : undefined,
    drawdownRate: closingEquities.length && peak > 0 ? rate : undefined,
  }
}

function validPrice(paise: number) {
  return Number.isSafeInteger(paise) && paise > 0
}

type BenchmarkCosts = { charge: bigint; slippage: bigint }

const zeroBenchmarkCosts: BenchmarkCosts = { charge: 0n, slippage: 0n }

function buyAtFirstOpen(budget: bigint, openPaise: number, { charge, slippage }: BenchmarkCosts) {
  const price = BigInt(openPaise) + slippage
  const shares = budget > charge ? (budget - charge) / price : 0n
  return { shares, residual: shares ? budget - shares * price - charge : budget }
}

function cutoffProceeds(shares: bigint, close: bigint, { charge, slippage }: BenchmarkCosts) {
  if (!shares) return 0n
  const price = close - slippage
  if (price <= 0n || price < charge) return undefined
  return shares * price - charge
}

function buyAndHold(startingCash: number, candles: ReplayCandle[], costs: BenchmarkCosts) {
  const first = candles[0]
  if (!first || !validPrice(first.openPaise)) return undefined
  // Integer division and equity multiplication stay exact, even for an unexpectedly large close.
  const cash = BigInt(startingCash)
  const { residual, shares } = buyAtFirstOpen(cash, first.openPaise, costs)
  const closingEquities: number[] = []
  for (const [index, candle] of candles.entries()) {
    if (!validPrice(candle.closePaise)) return undefined
    const close = BigInt(candle.closePaise)
    const proceeds = index === candles.length - 1 ? cutoffProceeds(shares, close, costs) : shares * close
    if (proceeds === undefined) return undefined
    const equity = residual + proceeds
    if (equity > Number.MAX_SAFE_INTEGER) return undefined
    closingEquities.push(Number(equity))
  }
  const netPnlPaise = closingEquities[closingEquities.length - 1] - startingCash
  return {
    netPnlPaise,
    netReturn: netPnlPaise / startingCash,
    ...drawdownAtCloses(startingCash, closingEquities),
  }
}

function buyAndHoldPool(run: ReplayResult, pool: NonNullable<ReplaySummary['stockPool']>, costs: BenchmarkCosts) {
  const symbols = new Set(pool.map(({ symbol }) => symbol))
  if (!pool.length || symbols.size !== pool.length) return undefined
  const startingCash = BigInt(run.initialCashPaise)
  const budget = startingCash / BigInt(pool.length)
  const holdings = new Map<string, { residual: bigint; shares: bigint; lastClose: bigint }>()
  const closingEquities: number[] = []
  const lastObservedFrame = run.frames.findLastIndex(
    (frame) => frame.stockPool?.stocks.some(({ candle }) => candle),
  )
  for (const [index, frame] of run.frames.entries()) {
    let observed = false
    for (const { symbol, candle } of frame.stockPool?.stocks ?? []) {
      if (!candle) continue
      if (!symbols.has(symbol) || !validPrice(candle.openPaise) || !validPrice(candle.closePaise)) return undefined
      observed = true
      const lastClose = BigInt(candle.closePaise)
      const holding = holdings.get(symbol)
      if (holding) holding.lastClose = lastClose
      else holdings.set(symbol, { ...buyAtFirstOpen(budget, candle.openPaise, costs), lastClose })
    }
    if (observed) {
      let equity = startingCash - BigInt(holdings.size) * budget
      for (const { residual, shares, lastClose } of holdings.values()) {
        const proceeds = index === lastObservedFrame ? cutoffProceeds(shares, lastClose, costs) : shares * lastClose
        if (proceeds === undefined) return undefined
        equity += residual + proceeds
      }
      if (equity > Number.MAX_SAFE_INTEGER) return undefined
      closingEquities.push(Number(equity))
    }
  }
  if (holdings.size !== pool.length || !closingEquities.length) return undefined
  const netPnlPaise = closingEquities[closingEquities.length - 1] - run.initialCashPaise
  return {
    netPnlPaise,
    netReturn: netPnlPaise / run.initialCashPaise,
    ...drawdownAtCloses(run.initialCashPaise, closingEquities),
  }
}

function closedTrades(fills: Fill[]) {
  const strategy = { wins: 0, closed: 0 }
  const all = { wins: 0, closed: 0 }
  let buy: Fill | undefined

  for (const fill of fills) {
    if (fill.shares !== 1 || !validPrice(fill.pricePaise) || typeof fill.cutoff !== 'boolean') {
      return undefined
    }
    if (fill.side === 'buy') {
      if (buy || fill.cutoff) return undefined
      buy = fill
    } else {
      if (fill.side !== 'sell') return undefined
      if (!buy) return undefined
      const won = fill.pricePaise - fill.chargesPaise > buy.pricePaise + buy.chargesPaise
      all.closed += 1
      if (won) all.wins += 1
      if (!fill.cutoff) {
        strategy.closed += 1
        if (won) strategy.wins += 1
      }
      buy = undefined
    }
  }

  return buy ? undefined : { strategy, all }
}

function closedPoolTrades(pool: NonNullable<ReplaySummary['stockPool']>, fills: Map<string, Fill[]>) {
  const strategy = { wins: 0, closed: 0 }
  const all = { wins: 0, closed: 0 }
  for (const { symbol } of pool) {
    const trades = closedTrades(fills.get(symbol) ?? [])
    if (!trades) return undefined
    strategy.wins += trades.strategy.wins
    strategy.closed += trades.strategy.closed
    all.wins += trades.all.wins
    all.closed += trades.all.closed
  }
  return { strategy, all }
}

export function stockPoolLabel(run: ReplaySummary) {
  return run.stockPool?.map(({ symbol }) => symbol).join(', ') ?? run.symbol ?? 'Unknown stock'
}

function stocksBySymbol(run: ReplaySummary) {
  return run.stockPool?.slice().sort((first, second) => first.symbol.localeCompare(second.symbol))
}

type CandleDataField = 'revision' | 'source' | 'adjustmentPolicy'

export function replayCandleDataLabel(run: ReplaySummary, field: CandleDataField) {
  return stocksBySymbol(run)?.map((stock) => `${stock.symbol} ${stock[field]}`).join(' · ')
    ?? run[field] ?? 'Unavailable'
}

export function replayCandleCoverageLabel(run: ReplayResult) {
  return stocksBySymbol(run)?.map((stock) =>
    `${stock.symbol} ${stock.observedCount} of ${run.totalSteps}`).join(' · ')
    ?? `${run.observedCount ?? run.frames.filter(({ candle }) => candle).length} of ${run.totalSteps}`
}

export function replayInputDifferences(first: ReplayResult, second: ReplayResult) {
  const firstStocks = stocksBySymbol(first)
  const secondStocks = stocksBySymbol(second)
  const samePoolMembers = firstStocks && secondStocks
    && firstStocks.length === secondStocks.length
    && firstStocks.every((stock, index) => stock.symbol === secondStocks[index].symbol)
  const data = (run: ReplayResult, stocks: ReplaySummary['stockPool'], field: CandleDataField) =>
    JSON.stringify(stocks?.map((stock) => [stock.symbol, stock[field]]) ?? [run[field]])

  return [
    stockPoolLabel(first) !== stockPoolLabel(second)
      ? (samePoolMembers ? 'stock pool order' : 'stock pools')
      : '',
    data(first, firstStocks, 'revision') !== data(second, secondStocks, 'revision') ? 'snapshot revisions' : '',
    data(first, firstStocks, 'source') !== data(second, secondStocks, 'source') ? 'candle sources' : '',
    data(first, firstStocks, 'adjustmentPolicy') !== data(second, secondStocks, 'adjustmentPolicy') ? 'candle adjustments' : '',
    first.startTime !== second.startTime || first.endTime !== second.endTime
      || first.sessionDate !== second.sessionDate
      || (first.endSessionDate ?? first.sessionDate) !== (second.endSessionDate ?? second.sessionDate)
      ? 'market ranges' : '',
    first.calendarId !== second.calendarId ? 'market calendars' : '',
    first.engineVersion !== second.engineVersion ? 'replay engine versions' : '',
    first.compiledBuild?.workerChecksum !== second.compiledBuild?.workerChecksum ? 'compiled worker builds' : '',
    first.venue !== second.venue ? 'venues' : '',
    first.currency !== second.currency ? 'currencies' : '',
    first.interval !== second.interval ? 'candle intervals' : '',
    first.initialCashPaise !== second.initialCashPaise ? 'starting cash' : '',
    first.chargePaise !== second.chargePaise || first.slippagePaise !== second.slippagePaise
      || first.costProfile?.model !== second.costProfile?.model ? 'simulation costs' : '',
  ].filter(Boolean)
}

export type TradeCounts = NonNullable<ReturnType<typeof closedTrades>>['all']

export function summarizeReplay(run: ReplayResult) {
  if (run.status !== 'completed' || run.cursor !== run.totalSteps || run.frames.length !== run.cursor) {
    throw new Error('The replay result is incomplete.')
  }

  const fills: Fill[] = []
  const stockFills = new Map<string, Fill[]>()
  const candles: ReplayCandle[] = []
  const closingEquities: number[] = []
  for (const frame of run.frames) {
    for (const event of frame.events) {
      if (event.type === 'fill') fills.push(event)
    }
    if (frame.candle) candles.push(frame.candle)
    for (const event of frame.stockPool?.events ?? []) {
      if (event.type !== 'fill') continue
      fills.push(event)
      const forStock = stockFills.get(event.symbol) ?? []
      forStock.push(event)
      stockFills.set(event.symbol, forStock)
    }
    if (frame.candle || frame.stockPool?.stocks.some(({ candle }) => candle)) {
      closingEquities.push(frame.equityPaise)
    }
  }

  const buyFills = fills.filter((fill) => fill.side === 'buy').length
  const chargesPaise = fills.reduce((sum, fill) => sum + fill.chargesPaise, 0)
  const slippagePaise = fills.reduce((sum, fill) => sum + fill.slippagePaise * fill.shares, 0)
  const zeroCosts = run.chargePaise === 0 && run.slippagePaise === 0
    && fills.every((fill) => fill.chargesPaise === 0 && fill.slippagePaise === 0)
  const fixedCosts = run.costProfile?.model === 'fixed-charge-adverse-slippage-v1'
    && run.costProfile.chargePaise === run.chargePaise
    && run.costProfile.slippagePaise === run.slippagePaise
    && fills.every((fill) => fill.chargesPaise === run.chargePaise && fill.slippagePaise === run.slippagePaise)
  const supported = (zeroCosts || fixedCosts) && run.strategy === 'infosys-sma-cross-v1'
    && run.initialCashPaise === 1_000_000
  let benchmarkCosts: BenchmarkCosts | undefined
  if (zeroCosts && !run.costProfile) {
    benchmarkCosts = zeroBenchmarkCosts
  } else if (fixedCosts && !zeroCosts && [run.chargePaise, run.slippagePaise].every(
    (cost) => Number.isSafeInteger(cost) && cost >= 0 && cost <= run.initialCashPaise,
  )) {
    benchmarkCosts = { charge: BigInt(run.chargePaise), slippage: BigInt(run.slippagePaise) }
  }
  const closingEquityPaise = run.frames.at(-1)?.equityPaise ?? run.initialCashPaise
  const netPnlPaise = closingEquityPaise - run.initialCashPaise
  return {
    buyFills,
    sellFills: fills.length - buyFills,
    chargesPaise,
    slippagePaise,
    closingEquityPaise,
    grossPnlPaise: zeroCosts || fixedCosts ? netPnlPaise + chargesPaise + slippagePaise : undefined,
    netPnlPaise,
    netReturn: run.initialCashPaise > 0 ? netPnlPaise / run.initialCashPaise : undefined,
    ...drawdownAtCloses(run.initialCashPaise, closingEquities),
    benchmark: supported && benchmarkCosts
      ? run.stockPool
        ? buyAndHoldPool(run, run.stockPool, benchmarkCosts)
        : buyAndHold(run.initialCashPaise, candles, benchmarkCosts)
      : undefined,
    trades: supported ? (run.stockPool ? closedPoolTrades(run.stockPool, stockFills) : closedTrades(fills)) : undefined,
  }
}
