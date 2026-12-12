export type ReplaySummary = {
  id: number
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

export type ReplayResult = ReplaySummary & {
  initialCashPaise: number
  chargePaise: number
  slippagePaise: number
  frames: {
    candle: ReplayCandle | null
    equityPaise: number
    events: (Fill | { type: 'hold' | 'skipped' | 'signal' | 'intent' | 'openingMissed' })[]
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
      const won = fill.pricePaise > buy.pricePaise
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

export type TradeCounts = NonNullable<ReturnType<typeof closedTrades>>['all']

export function summarizeReplay(run: ReplayResult) {
  if (run.status !== 'completed' || run.cursor !== run.totalSteps || run.frames.length !== run.cursor) {
    throw new Error('The replay result is incomplete.')
  }

  const fills: Fill[] = []
  const candles: ReplayCandle[] = []
  const closingEquities: number[] = []
  for (const frame of run.frames) {
    for (const event of frame.events) {
      if (event.type === 'fill') fills.push(event)
    }
    if (frame.candle) {
      candles.push(frame.candle)
      closingEquities.push(frame.equityPaise)
    }
  }

  const buyFills = fills.filter((fill) => fill.side === 'buy').length
  const chargesPaise = fills.reduce((sum, fill) => sum + fill.chargesPaise, 0)
  const zeroCosts = run.chargePaise === 0 && run.slippagePaise === 0
    && fills.every((fill) => fill.chargesPaise === 0 && fill.slippagePaise === 0)
  // Only the original single-stock, one-share replay is covered by these calculations.
  const supported = zeroCosts && run.strategy === 'infosys-sma-cross-v1'
    && run.initialCashPaise === 1_000_000
  const closingEquityPaise = run.frames.at(-1)?.equityPaise ?? run.initialCashPaise
  const netPnlPaise = closingEquityPaise - run.initialCashPaise
  return {
    buyFills,
    sellFills: fills.length - buyFills,
    chargesPaise,
    closingEquityPaise,
    grossPnlPaise: zeroCosts ? netPnlPaise : undefined,
    netPnlPaise,
    netReturn: run.initialCashPaise > 0 ? netPnlPaise / run.initialCashPaise : undefined,
    ...drawdownAtCloses(run.initialCashPaise, closingEquities),
    benchmark: supported ? buyAndHold(run.initialCashPaise, candles) : undefined,
    trades: supported ? closedTrades(fills) : undefined,
  }
}
