# Remaining work

The app already has snapshot import in Backtest setup, a compiled Strategies library with versioned presets, and standalone backtests for SMA, Opening Range Breakout, and Turn of the Month. The build discovers those strategy crates. Recorded paper trading, incoming paper feed adapters, and read-only Zerodha integration exist; real-money submission is disabled. The baseline UI fixes are recorded in the [design audit](docs/DESIGN-AUDIT.md).

## Small

- [ ] Document Zerodha Kite Connect API key and secret setup, including the local callback `http://127.0.0.1:8080/api/broker/zerodha/callback`, production redirect, and reconnect steps. Distinguish Kite Connect from Kite CLI.
- [ ] Publish the [browser acceptance workflow](.github/workflows/browser-acceptance.yml) to GitHub and require **Browser acceptance (required)** on `master`. Leave the pending suite non-blocking.

## Medium

- [ ] Start the backend efficiency pass with Portfolio. Measure initial response size, snapshot query work, and broker refresh time with short and long saved histories. Keep the existing Rust app and PostgreSQL deployment; hide provider, persistence, and fallback details behind a small Portfolio interface. Review Backtest separately without changing its immutable input contract.
- [x] Add optional pre-range SMA warm-up: fetch and pin available candles without blocking launch on a shortfall.
- [x] Support 15-minute SMA signals using complete one-minute candles, with execution still at the next minute open.
- [x] Require a complete exchange week for weekly SMA and verify evaluation at the last trading close, including a holiday week.
- [ ] Complete backtest coverage and automatic backfill for declared intervals. Expand verified NSE calendar and auction coverage. Add daily input support when the first strategy requiring daily candles is registered.
- [ ] Extend tariff coverage and tariff-aware reporting, add saved-run comparison, and retain verified builds so exact reruns survive upgrades.
- [ ] Move browser-local symbol baskets into shared workspace storage for Strategies and Screener.
- [ ] Qualify the Upstox paper feed for this use and verify authenticated NSE coverage, quote freshness, reconnects, and automatic source assignment during market hours.
- [ ] Finish live candlestick views and historical market inspection, including source, freshness, and gap indicators.
- [ ] Add session-protected OpenAPI and Swagger UI.
- [ ] Measure remaining build bottlenecks and expand the required acceptance suite as scenarios pass.

## Large

- [ ] Add execution adapters and point-in-time inputs for more research strategies. Move eligible batch strategies onto the paper worker. Keep each strategy's rules, settings, and data requirements in its crate; preserve existing fill and timing behavior when changing simulators.
- [ ] Complete paper accounting for fees, cash and settlement, and finish order lifecycle, recovery, and net P&L reporting.
- [ ] Implement authorized Zerodha execution with durable order attribution and reconciliation.
- [ ] Build [repository-backed strategy generation](docs/adr/0008-build-generated-strategies-outside-the-app.md), including verified build status and retries.
- [ ] Build Screener and Insights.
- [ ] Add dated holdings snapshots, classifications, and fund constituent weights for the production portfolio.
- [ ] Rehearse the private release with live charts, paper operation, worker recovery, and an off-host backup restore. Keep real submissions disabled during rehearsal.

## Deferred

- Interactive Replay.
- Optional source overrides in deployment review, after automatic assignment works. Do not require manual source selection.

See the [product specification](docs/SPEC.md) and [technical specification](docs/TECHNICAL-SPEC.md) for acceptance criteria.
