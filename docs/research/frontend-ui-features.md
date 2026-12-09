# Frontend research

Research notes from 8 December 2026. [Approved design](../DESIGN.md) · [Current implementation](../TECHNICAL-SPEC.md#current-implementation)

## Comparable products

- TradingView's strategy report shows performance, trades, data dates, inputs, capital, commissions, and slippage. Its broker emulator documents what it assumes about price moves within each candle. [TradingView strategy documentation](https://tradingview.com/pine-script-docs/concepts/strategies/)
- QuantConnect expands orders into updates, fills, and cancellations, and expands closed trades into their fills. Reports include cumulative strategy and benchmark returns. [QuantConnect results](https://www.quantconnect.com/docs/v2/local-platform/backtesting/results) · [QuantConnect reports](https://www.quantconnect.com/docs/v2/lean-cli/reports)
- QuantConnect paper trading runs an algorithm on incoming data with simulated capital and fills. TradingView's paper account manager shows positions, available funds, order history, and realized and unrealized P&L. [QuantConnect Paper Trading](https://www.quantconnect.com/docs/v2/cloud-platform/live-trading/brokerages/quantconnect-paper-trading) · [TradingView account manager](https://www.tradingview.com/support/solutions/43000786138-what-is-the-account-manager/)
- Zerodha Console lets traders filter holdings by account, date, and sector, and inspect performance contributors. [Zerodha Console analytics](https://support.zerodha.com/category/console/portfolio/console-holdings/articles/console-analytics)
- Streak announced that its services would end on 10 December 2026 and that it would delete user data. That leaves users without saved inputs and settings unless they kept a copy. Demand for a replacement remains untested. [Streak notice](https://www.streak.tech/notice) · [Zerodha support notice](https://support.zerodha.com/category/trading-and-markets/alerts-and-nudges/kite-alerts/articles/set-a-technical-indicator-based-alert-using-sentinel)

## Usability questions

- Ask a trader to explain the ₹103 next-open fill from a ₹100 signal close, then explain why another buy expired when its next candle was missing. Record where they looked for each answer. [Replay fixtures](../TECHNICAL-SPEC.md#nautilustrader-adoption-test)
- Ask a trader to find a paper buy affected by a feed gap and explain how much cash remains reserved. Ask where they would look if they requested a close while the feed was recovering. [Paper operation](../SPEC.md#paper-operation)
- Test whether the in-app trace answers investigation questions before considering CSV export. [QuantConnect export precedent](https://www.quantconnect.com/docs/v2/local-platform/backtesting/results) · [Related discovery proposals](strategy-and-trading.md#what-to-put-in-front-of-a-trader)
