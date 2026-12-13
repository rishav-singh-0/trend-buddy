import { deepStrictEqual } from 'node:assert'
import { test } from 'node:test'

import {
  costModelLabel,
  costProfileLabel,
  replayCandleCoverageLabel,
  replayCandleDataLabel,
  replayInputDifferences,
  summarizeReplay,
  type ReplayResult,
} from '../src/replay-comparison.ts'

const profile = {
  id: 1,
  name: 'Fixed simulation costs',
  model: 'fixed-charge-adverse-slippage-v1',
  chargePaise: 5_000,
  slippagePaise: 10_000,
}

const singleStock: ReplayResult = {
  id: 1,
  strategy: 'infosys-sma-cross-v1',
  revision: 'revision-1',
  symbol: 'INFY',
  sessionDate: '2026-01-05',
  config: { fastPeriod: 2, slowPeriod: 3 },
  status: 'completed',
  cursor: 2,
  totalSteps: 2,
  initialCashPaise: 1_000_000,
  costProfile: profile,
  chargePaise: profile.chargePaise,
  slippagePaise: profile.slippagePaise,
  frames: [
    { candle: { openPaise: 190_000, closePaise: 180_000 }, equityPaise: 1_000_000, events: [] },
    { candle: { openPaise: 180_000, closePaise: 230_000 }, equityPaise: 1_000_000, events: [] },
  ],
}

test('buy-and-hold uses the saved fixed simulation costs for a single equity', () => {
  // Four shares at 200,000 plus 5,000 leave 195,000 in cash.
  // The first close is worth 915,000. At cutoff, four shares at 220,000
  // less 5,000 add 875,000 in proceeds, for final equity of 1,070,000.
  deepStrictEqual(summarizeReplay(singleStock).benchmark, {
    netPnlPaise: 70_000,
    netReturn: 0.07,
    drawdownPaise: 85_000,
    drawdownRate: 0.085,
  })
})

test('buy-and-hold splits a stock pool equally and uses each stock’s last available close', () => {
  const stockPool = ['INFY', 'TCS', 'WIPRO'].map((symbol) => ({
    symbol, revision: 'revision-1', source: 'fixture', adjustmentPolicy: 'unadjusted', observedCount: 2,
  }))
  const frame = (candles: Partial<Record<string, { openPaise: number; closePaise: number }>>) => ({
    candle: null,
    equityPaise: 1_000_000,
    events: [],
    stockPool: {
      stocks: stockPool.map(({ symbol }) => ({ symbol, candle: candles[symbol] ?? null, shares: 0 })),
      events: [],
    },
  })
  const run: ReplayResult = {
    ...singleStock,
    stockPool,
    cursor: 4,
    totalSteps: 4,
    frames: [
      frame({ INFY: { openPaise: 140_000, closePaise: 145_000 } }),
      frame({
        INFY: { openPaise: 145_000, closePaise: 180_000 },
        TCS: { openPaise: 300_000, closePaise: 290_000 },
        WIPRO: { openPaise: 330_000, closePaise: 330_000 },
      }),
      frame({ TCS: { openPaise: 290_000, closePaise: 340_000 } }),
      frame({}),
    ],
  }
  // Each budget is 333,333, with one paise left over. WIPRO stays in cash:
  // one share at its slipped open would exceed its budget before the charge.
  // At cutoff INFY contributes 363,333, TCS 343,333 and WIPRO 333,333.
  // The first close is worth 985,000 because the other stocks have yet to open.
  deepStrictEqual(summarizeReplay(run).benchmark, {
    netPnlPaise: 40_000,
    netReturn: 0.04,
    drawdownPaise: 15_000,
    drawdownRate: 0.015,
  })
})

test('a saved zero-cost replay retains its buy-and-hold result', () => {
  const run = { ...singleStock, costProfile: undefined, chargePaise: 0, slippagePaise: 0 }
  // Five shares at 190,000 leave 50,000 in cash. The first close is worth
  // 950,000, and five shares at the cutoff close bring equity to 1,200,000.
  deepStrictEqual(summarizeReplay(run).benchmark, {
    netPnlPaise: 200_000,
    netReturn: 0.2,
    drawdownPaise: 50_000,
    drawdownRate: 0.05,
  })
})

test('buy-and-hold includes cutoff costs in the final drawdown', () => {
  const run: ReplayResult = {
    ...singleStock,
    cursor: 1,
    totalSteps: 1,
    frames: [{ candle: { openPaise: 190_000, closePaise: 190_000 }, equityPaise: 1_000_000, events: [] }],
  }
  // Four shares each incur 20,000 paise in round-trip slippage, plus two charges of 5,000.
  deepStrictEqual(summarizeReplay(run).benchmark, {
    netPnlPaise: -90_000,
    netReturn: -0.09,
    drawdownPaise: 90_000,
    drawdownRate: 0.09,
  })
})

test('buy-and-hold is unavailable when the saved model is unsupported or its costs disagree', () => {
  for (const costProfile of [
    undefined,
    { ...profile, model: 'unknown' },
    { ...profile, chargePaise: 6_000 },
  ]) {
    deepStrictEqual(summarizeReplay({ ...singleStock, costProfile }).benchmark, undefined)
  }
})

test('buy-and-hold is unavailable when the simulated cutoff sale cannot execute', () => {
  for (const closePaise of [10_000, 14_999]) {
    const run: ReplayResult = {
      ...singleStock,
      frames: [
        singleStock.frames[0],
        { candle: { openPaise: 180_000, closePaise }, equityPaise: 1_000_000, events: [] },
      ],
    }
    deepStrictEqual(summarizeReplay(run).benchmark, undefined)
  }
})


test('comparison identifies different data and execution assumptions from the saved runs', () => {
  const stockPool = ['INFY', 'TCS'].map((symbol) => ({
    symbol, revision: 'revision-1', source: 'original', adjustmentPolicy: 'raw', observedCount: 2,
  }))
  const original: ReplayResult = { ...singleStock, stockPool }
  const changed: ReplayResult = {
    ...original,
    stockPool: [stockPool[0], { ...stockPool[1], source: 'revised', adjustmentPolicy: 'adjusted' }],
    costProfile: { ...profile, model: 'another-model' },
    chargePaise: 6_000,
  }
  deepStrictEqual(replayInputDifferences(original, changed), [
    'candle sources', 'candle adjustments', 'simulation costs',
  ])
})

test('comparison keeps lookback changes comparable when the saved inputs match', () => {
  const rerun = {
    ...singleStock,
    endSessionDate: singleStock.sessionDate,
    config: { fastPeriod: 3, slowPeriod: 5 },
  }
  deepStrictEqual(replayInputDifferences(singleStock, rerun), [])
})

const stockPool = [
  { symbol: 'TCS', revision: 'revision-2', source: 'fixture-2', adjustmentPolicy: 'raw', observedCount: 1 },
  { symbol: 'INFY', revision: 'revision-1', source: 'fixture-1', adjustmentPolicy: 'adjusted', observedCount: 2 },
]

test('comparison identifies recorded engine changes even without worker checksums', () => {
  const poolRun = { ...singleStock, stockPool, costProfile: undefined, chargePaise: 0, slippagePaise: 0 }
  const legacy = { ...poolRun, engineVersion: 3 }
  const current = { ...poolRun, engineVersion: 4 }
  deepStrictEqual(replayInputDifferences(legacy, current), ['replay engine versions'])
  deepStrictEqual(replayInputDifferences(poolRun, current), ['replay engine versions'])
})

test('comparison identifies stock pool order without reporting changed candle provenance', () => {
  const first = { ...singleStock, stockPool }
  const reordered = { ...first, stockPool: [...stockPool].reverse() }

  deepStrictEqual(replayInputDifferences(first, reordered), ['stock pool order'])
  for (const run of [first, reordered]) {
    deepStrictEqual(replayCandleDataLabel(run, 'revision'), 'INFY revision-1 · TCS revision-2')
    deepStrictEqual(replayCandleDataLabel(run, 'source'), 'INFY fixture-1 · TCS fixture-2')
    deepStrictEqual(replayCandleDataLabel(run, 'adjustmentPolicy'), 'INFY adjusted · TCS raw')
    deepStrictEqual(replayCandleCoverageLabel(run), 'INFY 2 of 2 · TCS 1 of 2')
  }
  deepStrictEqual(first.stockPool.map(({ symbol }) => symbol), ['TCS', 'INFY'])
})

test('comparison names intentional zero costs and preserves recorded cost models', () => {
  const zeroCostRun = { ...singleStock, costProfile: undefined, chargePaise: 0, slippagePaise: 0 }
  deepStrictEqual(costModelLabel(zeroCostRun), 'Zero simulated costs')
  deepStrictEqual(costModelLabel(singleStock), 'fixed-charge-adverse-slippage-v1')
  deepStrictEqual(costModelLabel({ ...singleStock, costProfile: undefined }), 'Legacy settings')
})

test('Zerodha keeps run P&L and fill counts while omitting trade wins and buy-and-hold', () => {
  const run: ReplayResult = {
    ...singleStock,
    chargePaise: 0,
    slippagePaise: 0,
    costProfile: {
      id: -1, name: 'Zerodha', model: 'zerodha-nse-cash-v1', chargePaise: 0, slippagePaise: 0,
      broker: { type: 'zerodhaNseCashV1' },
    },
    frames: [
      {
        ...singleStock.frames[0],
        events: [
          { type: 'fill', side: 'buy', shares: 1, pricePaise: 200_000, chargesPaise: 400, slippagePaise: 0, cutoff: false },
          { type: 'fill', side: 'sell', shares: 1, pricePaise: 200_000, chargesPaise: 200, slippagePaise: 0, cutoff: false },
          { type: 'fill', side: 'buy', shares: 1, pricePaise: 190_000, chargesPaise: 200, slippagePaise: 0, cutoff: false },
        ],
      },
      {
        ...singleStock.frames[1],
        equityPaise: 999_450,
        // A refund posted on this sale can belong to an earlier trade.
        events: [{ type: 'fill', side: 'sell', shares: 1, pricePaise: 189_950, chargesPaise: -300, slippagePaise: 0, cutoff: true }],
      },
    ],
  }
  const { benchmark, buyFills, sellFills, chargesPaise, grossPnlPaise, netPnlPaise, trades } = summarizeReplay(run)
  deepStrictEqual({ benchmark, buyFills, sellFills, chargesPaise, grossPnlPaise, netPnlPaise, trades }, {
    benchmark: undefined,
    buyFills: 2,
    sellFills: 2,
    chargesPaise: 500,
    grossPnlPaise: -50,
    netPnlPaise: -550,
    trades: undefined,
  })
})

test('Groww is labeled as a broker and its fees count toward net performance', () => {
  const costProfile = {
    id: -2, name: 'Groww NSE Cash Equity', model: 'groww-nse-cash-v1',
    chargePaise: 0, slippagePaise: 0, broker: { type: 'growwNseCashV1' } as const,
  }
  const [first, last] = singleStock.frames
  const metrics = summarizeReplay({
    ...singleStock, costProfile, chargePaise: 0, slippagePaise: 0,
    frames: [
      { ...first, events: [{ type: 'fill', side: 'buy', shares: 1, pricePaise: 12_000, chargesPaise: 356, slippagePaise: 0, cutoff: false }] },
      { ...last, equityPaise: 1_001_232, events: [{ type: 'fill', side: 'sell', shares: 1, pricePaise: 14_000, chargesPaise: 412, slippagePaise: 0, cutoff: true }] },
    ],
  })
  deepStrictEqual(costProfileLabel(costProfile), 'Groww · NSE cash equity')
  deepStrictEqual([metrics.chargesPaise, metrics.grossPnlPaise, metrics.netPnlPaise], [768, 2_000, 1_232])
})

test('the custom pool benchmark can fund cutoff charges from shared cash', () => {
  const run: ReplayResult = {
    ...singleStock,
    stockPool,
    chargePaise: 0,
    slippagePaise: 0,
    costProfile: {
      ...profile, model: 'custom-side-charge-v1', chargePaise: 0, slippagePaise: 0,
      broker: { type: 'custom', buyChargePaise: 0, sellChargePaise: 200_000 },
    },
    cursor: 1,
    totalSteps: 1,
    frames: [{
      candle: null,
      equityPaise: 1_000_000,
      events: [],
      stockPool: {
        stocks: [
          { symbol: 'TCS', candle: { openPaise: 190_000, closePaise: 20_000 }, shares: 0 },
          { symbol: 'INFY', candle: { openPaise: 600_000, closePaise: 600_000 }, shares: 0 },
        ],
        events: [],
      },
    }],
  }
  // The two TCS shares leave 120,000 in cash. The untouched INFY budget
  // covers the rest of the 160,000 cutoff debit.
  deepStrictEqual(summarizeReplay(run).benchmark?.netPnlPaise, -540_000)
})

test('custom buy-and-hold cutoff can use order proceeds and residual cash', () => {
  const run: ReplayResult = {
    ...singleStock,
    chargePaise: 0,
    slippagePaise: 0,
    costProfile: {
      ...profile, model: 'custom-side-charge-v1', chargePaise: 0, slippagePaise: 0,
      broker: { type: 'custom', buyChargePaise: 0, sellChargePaise: 130_000 },
    },
    frames: [
      { candle: { openPaise: 190_000, closePaise: 190_000 }, equityPaise: 1_000_000, events: [] },
      { candle: { openPaise: 190_000, closePaise: 20_000 }, equityPaise: 1_000_000, events: [] },
    ],
  }
  // Five shares leave 50,000 in cash. Cutoff proceeds are 100,000 before the charge.
  deepStrictEqual(summarizeReplay(run).benchmark?.netPnlPaise, -980_000)
  run.frames[1].candle!.closePaise = 10_000
  deepStrictEqual(summarizeReplay(run).benchmark, undefined)
})

test('custom profiles use the saved buy and sell charges for buy-and-hold', () => {
  const run: ReplayResult = {
    ...singleStock,
    chargePaise: 0,
    costProfile: {
      ...profile, model: 'custom-side-charge-v1', chargePaise: 0,
      broker: { type: 'custom', buyChargePaise: 5_000, sellChargePaise: 10_000 },
    },
  }
  // Four shares at 200,000 plus 5,000 leave 195,000 in cash.
  // Four shares at the slipped cutoff price of 220,000 yield 870,000 after the sell charge.
  deepStrictEqual(summarizeReplay(run).benchmark, {
    netPnlPaise: 65_000,
    netReturn: 0.065,
    drawdownPaise: 85_000,
    drawdownRate: 0.085,
  })
  deepStrictEqual(replayInputDifferences(run, {
    ...run,
    costProfile: { ...run.costProfile!, broker: { type: 'custom', buyChargePaise: 10_000, sellChargePaise: 5_000 } },
  }), ['simulation costs'])
})
