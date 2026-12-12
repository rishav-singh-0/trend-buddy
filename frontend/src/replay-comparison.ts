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

function buyAndHold(startingCash: number, candles: ReplayCandle[]) {
  const first = candles[0]
  if (!first || !validPrice(first.openPaise)) return undefined
  // Integer division and equity multiplication stay exact, even for an unexpectedly large close.
  const cash = BigInt(startingCash)
  const open = BigInt(first.openPaise)
  const shares = cash / open
  const residual = cash % open
  const closingEquities: number[] = []
  for (const candle of candles) {
    if (!validPrice(candle.closePaise)) return undefined
    const equity = residual + shares * BigInt(candle.closePaise)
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

function buyAndHoldPool(run: ReplayResult, pool: NonNullable<ReplaySummary['stockPool']>) {
  const startingCash = BigInt(run.initialCashPaise)
  const budget = startingCash / BigInt(pool.length)
  const holdings = new Map<string, { residual: bigint; shares: bigint; lastClose: bigint }>()
  const closingEquities: number[] = []
  for (const frame of run.frames) {
    let observed = false
    for (const { symbol, candle } of frame.stockPool?.stocks ?? []) {
      if (!candle) continue
      if (!validPrice(candle.openPaise) || !validPrice(candle.closePaise)) return undefined
      observed = true
      const holding = holdings.get(symbol)
      if (holding) holding.lastClose = BigInt(candle.closePaise)
      else {
        const open = BigInt(candle.openPaise)
        holdings.set(symbol, { residual: budget % open, shares: budget / open, lastClose: BigInt(candle.closePaise) })
      }
    }
    if (observed) {
      let equity = startingCash - BigInt(holdings.size) * budget
      for (const { residual, shares, lastClose } of holdings.values()) equity += residual + shares * lastClose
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
    benchmark: supported && zeroCosts ? (run.stockPool ? buyAndHoldPool(run, run.stockPool) : buyAndHold(run.initialCashPaise, candles)) : undefined,
    trades: supported ? (run.stockPool ? closedPoolTrades(run.stockPool, stockFills) : closedTrades(fills)) : undefined,
  }
}
