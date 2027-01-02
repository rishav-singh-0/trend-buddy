# Remaining work

The app already has snapshot import in Backtest setup, a compiled Strategies library with versioned presets, and standalone backtests for SMA, Opening Range Breakout, and Turn of the Month. The build discovers those strategy crates. Recorded paper trading, incoming paper feed adapters, and read-only Zerodha integration exist; real-money submission is disabled. The baseline UI fixes are recorded in the [design audit](docs/DESIGN-AUDIT.md).

## Small

- [ ] Publish the [browser acceptance workflow](.github/workflows/browser-acceptance.yml) to GitHub and require **Browser acceptance (required)** on `master`. Leave the pending suite non-blocking.

## Medium

- [ ] Support Kite CLI-style Zerodha sign-in with user ID, password and 2FA, without a CLI dependency. Verify historical data access separately from login.

- [ ] Measure live Portfolio broker refresh time separately. Review Backtest separately without changing its immutable input contract.

- [ ] Complete backtest coverage and automatic backfill for declared intervals. Expand verified NSE calendar and auction coverage. Add daily input support when the first strategy requiring daily candles is registered.
- [ ] Extend tariff coverage and tariff-aware reporting, add saved-run comparison, and retain verified builds so exact reruns survive upgrades.
- [ ] Move browser-local symbol baskets into shared workspace storage for Strategies and Screener.
- [ ] Qualify the Upstox paper feed for this use and verify authenticated NSE coverage, quote freshness, reconnects, and automatic source assignment during market hours.
- [ ] Finish live candlestick views and historical market inspection, including source, freshness, and gap indicators.
- [ ] Verify direct local access without OAuth, loopback-only exposure and rejection of untrusted hosts and cross-origin commands. Apply the same access rules to OpenAPI and Swagger UI.
- [ ] Measure remaining build bottlenecks and expand the required acceptance suite as scenarios pass.

## Large

- [ ] Add execution adapters and point-in-time inputs for more research strategies. Move eligible batch strategies onto the paper worker. Keep each strategy's rules, settings, and data requirements in its crate; preserve existing fill and timing behavior when changing simulators.
- [ ] Support local paper by default and optional remote paper with the same matcher. Verify remote operation while the personal computer is off.
- [ ] Complete paper accounting for fees, cash and settlement, and finish order lifecycle, recovery, and net P&L reporting.
- [ ] Provide a first-install CLI and local Settings controls for runner connection, health, redacted logs and updates. Verify routine operation without a terminal.
- [ ] Package the [remote live runner](docs/adr/0011-local-workspace-remote-live-runner.md) as a native Linux binary with embedded SQLite. Use one tested build command for GitHub Actions and independent local Docker builds. Transfer verified releases over SSH and supervise with systemd. Test approved scheduled activation with the Mac offline and deferral when an order opens after approval. Connect the workspace over SSH with HTTP commands and SSE updates. Measure its footprint and test execution with the local computer off, reconnect and restart recovery.
- [ ] Apply [native NautilusTrader reuse](docs/adr/0012-native-nautilus-first.md). Compare existing batch simulators, paper matching, aggregation, risk and reporting with native behavior. Verify independent native strategy instances without duplicating routing or account state.
- [ ] Verify the runner’s NautilusTrader adapter across Paper and mock Live, including account isolation, shared runner recovery and memory use as deployment count grows.
- [ ] Implement authorized Zerodha execution with durable order attribution and reconciliation.
- [ ] Build [repository-backed strategy generation](docs/adr/0008-build-generated-strategies-outside-the-app.md), including verified build status and retries.
- [ ] Build Screener and Insights.
- [ ] Add dated holdings snapshots, classifications, and fund constituent weights for the production portfolio.
- [ ] Rehearse the private release with live charts, paper operation, worker recovery, and an off-host backup restore. Keep real submissions disabled during rehearsal.

## Deferred

- Optional source overrides in deployment review, after automatic assignment works. Do not require manual source selection.

See the [product specification](docs/SPEC.md) and [technical specification](docs/TECHNICAL-SPEC.md) for acceptance criteria.
