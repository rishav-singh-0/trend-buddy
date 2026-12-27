
Add zerodha guide for getting api key and secret and setting callback api
http://127.0.0.1:8080/api/broker/zerodha/callback

## Remaining spec work

- Strategy library and authoring
- Backtesting: SMA, Opening Range Breakout, and Turn of the Month launch through build-discovered strategy crates. Next: support more research strategies, extend tariffs and warm-up coverage, and retain old builds for reruns.
- Reduce compilation time

- Add robhust verification steps

- Live data and paper trading
  - Validate the incoming Upstox paper adapter against an authenticated NSE stock pool during market hours; move the historical batch strategies onto the point-in-time worker and wire real broker execution and reconciliation. Add daily input support when the first strategy declaring daily candles is registered.
  - After automatic source assignment works, consider an optional source override before confirmation. Do not require a source choice during deployment.
- Insights and Screener
- Release verification

## Make new strategies plug into backtests

- Keep each compiled strategy's rules, versioned settings, and data requirements in one crate. Adding a strategy should require no handwritten changes outside that crate.
- Discover strategy crates during the repository build and publish the deployed definitions and capabilities from the discovered strategies. Keep the existing [build-outside-the-app decision](docs/adr/0008-build-generated-strategies-outside-the-app.md).
- Follow NautilusTrader's separation: strategies process market events and submit orders; the shared backtest runtime owns replay, matching, accounting, and results. Verify existing fill and timing behavior before replacing a simulator.
