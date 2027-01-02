import { deepStrictEqual, strictEqual } from 'node:assert'
import { test } from 'node:test'
import { brokerHoldingQuantity, holdingsView, type Filters, type PortfolioSnapshot } from '../src/holdings.ts'

const snapshot: PortfolioSnapshot = {
  date: '2026-12-18',
  holdings: [
    { symbol: 'INFY', asset: 'equity', horizon: 'long', invested: 40_000, current: 50_000, cap: 'Large cap', sector: 'Technology' },
    { symbol: 'Fund', asset: 'fund', horizon: 'mid', invested: 45_000, current: 50_000,
      constituents: [{ symbol: 'INFY', weight: 0.2 }] },
    { symbol: 'Cash', asset: 'cash', horizon: 'untagged', invested: 10_000, current: 10_000 },
  ],
}
const all: Filters = { date: snapshot.date, assets: ['equity', 'fund'], horizon: 'all' }

test('fund look-through increases stock exposure without changing allocation or concentration', () => {
  const direct = holdingsView(snapshot, all, 'current', false)
  const lookThrough = holdingsView(snapshot, all, 'current', true)

  strictEqual(direct.stockTotal, 50_000)
  strictEqual(lookThrough.stockTotal, 60_000)
  deepStrictEqual(lookThrough.sectors, [['Technology', 60_000]])
  deepStrictEqual(lookThrough.allocation, [['Equity', 50_000], ['Debt', 0], ['Mutual funds', 50_000], ['Cash', 0], ['Unclassified', 0]])
  strictEqual(lookThrough.largest, 50_000)
  strictEqual(lookThrough.total, 100_000)
})

test('basis and horizon apply to all filtered totals', () => {
  const view = holdingsView(snapshot, { ...all, horizon: 'mid' }, 'invested', true)
  strictEqual(view.total, 45_000)
  strictEqual(view.stockTotal, 9_000)
  strictEqual(view.count, 1)
})

test('an asset filter can leave valid holdings with no stock exposure', () => {
  const view = holdingsView(snapshot, { ...all, assets: ['cash'] }, 'current', true)
  strictEqual(view.total, 10_000)
  strictEqual(view.stockTotal, 0)
  strictEqual(view.hasFunds, false)
  strictEqual(view.hasUnclassifiedExposure, false)
})

test('unclassified instruments count toward allocation without becoming stocks', () => {
  const unclassified: PortfolioSnapshot = {
    date: snapshot.date,
    holdings: [{ symbol: 'Unmatched', asset: 'unknown', horizon: 'untagged', invested: 70, current: 100 }],
  }
  const view = holdingsView(unclassified, { ...all, assets: ['unknown'] }, 'current', false)
  strictEqual(view.stockTotal, 0)
  strictEqual(view.total, 100)
  strictEqual(view.hasUnclassifiedExposure, true)
  deepStrictEqual(view.allocation.at(-1), ['Unclassified', 100])
})

test('broker quantities count pledged and financed holdings without changing old snapshots', () => {
  const row = { isin: '', exchange: 'NSE', symbol: 'TEST', quantity: 0, t1Quantity: 0,
    usedQuantity: 0, averagePrice: 100, lastPrice: 110 }
  strictEqual(brokerHoldingQuantity({ ...row, collateralQuantity: 444 }), 444)
  strictEqual(brokerHoldingQuantity({ ...row, quantity: 51, collateralQuantity: 134 }), 185)
  strictEqual(brokerHoldingQuantity({ ...row, quantity: 3, t1Quantity: 2, usedQuantity: 1 }), 4)
  strictEqual(brokerHoldingQuantity({ ...row, mtf: { quantity: 10, used_quantity: 2 } }), 8)
  strictEqual(brokerHoldingQuantity({ ...row, quantity: 2.125, collateralQuantity: 0.5, coinFund: true }), 2.625)
})
