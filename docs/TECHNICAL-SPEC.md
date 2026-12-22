# Trend Buddy technical specification

This spec describes how to build and host private historical replay and live paper operation. The [product specification](SPEC.md) defines the trading rules, and the [approved design](DESIGN.md) defines the screens.

## Current implementation

- Dashboard shows portfolio totals, a filterable holdings breakdown, deployed paper strategies, the Order Book, and recent backtests. Market Data reads the snapshot revision and session chosen for inspection. [Dashboard frontend specification](DASHBOARD-SPEC.md) · [Screen inventory](DESIGN.md#screen-inventory)
- Local Compose runs PostgreSQL 17 with TimescaleDB Community Edition. The retained migration defines the candle-series catalog, snapshot revisions and historical candles, and the live candle hypertable. App startup applies the migration to fresh databases and retains existing revision IDs. [Candle migration](../backend/migrations/0001_candle_storage.sql)
- The local NSE sample loader reads cached one-minute candles and instrument metadata. It writes snapshot revisions directly to PostgreSQL and reuses identical revisions on reruns. [Local NSE candle sample](../README.md#local-nse-candle-sample)
- The private workspace supports GitHub sign-in with one configured numeric account ID. Local Compose can run on loopback without GitHub configuration for development. Session expiry or logout also ends authenticated streams.
- Market Data can register a new NSE equity during its first JSON upload, import a declared regular session, report gaps, and reopen the immutable revision.
- The compiled SMA replays one or more NSE equities with one snapshot revision per stock across the selected regular sessions. A pool records its evaluation order and uses one shared ₹10,000 cash account and one share per order. Backtest setup offers zero costs, the Zerodha and Groww NSE cash-equity tariffs, and named custom profiles with separate fixed buy and sell charges and adverse slippage per share. Saved runs pin the selected cost model and its parameters. At a common boundary, the worker collects completed candles, evaluates the SMA in the recorded stock order, and processes opening orders against shared buying power. New backtests pin the deploy-built worker checksum alongside the compiled SMA version and build metadata. Before publishing progress, the worker verifies its identity, the execution version, each pinned input, the recorded calendar and session windows, and the committed prefix.
- Recorded paper trading uses one persisted playback clock and quote budget across two compiled example strategies. The workflow covers IOC fills, fund reservations, gap and restart reconciliation, soft close and square-off. The bundled quote recording is synthetic. Its cash ledger uses gross fills and immediate simulated proceeds. Broker credit, fees, and the live feed adapter remain to be integrated.

## Implementation layers

Historical replay, live candlestick streaming, and paper operation are required end-product capabilities. The sequence below describes the order of integration and the checks at each layer. See the [product scope](SPEC.md#end-product-scope) for the complete set of confirmed capabilities.

For a multi-session backtest, select one immutable snapshot revision per symbol that covers the entire requested range. If the source data is supplied as separate daily files, publish the range as a single revision before creating the backtest.

1. Verify the [replay adoption fixtures](#nautilustrader-adoption-test) headlessly through the native strategy submission path. Use the labeled synthetic fixture with 362 of 375 candles for gap cases and the 31 December 2025 archive for the built-in example.
2. Connect candle storage, the replay worker, and Axum commands, queries, and committed progress. Verify deterministic recovery from pinned inputs and preservation of existing candle revision IDs.
3. Build Dashboard and the Compact record replay in Svelte using the approved design. Verify cursor, event, and account behavior together, including independent chart timeframe changes.
4. Complete the private backtest workspace with compiled strategy and preset selection, snapshot import and coverage, backtest setup, saved results, comparison, and GitHub access. Test access control, overlapping imports, failed writes, and saved-run reproducibility.
5. Select the live feed in parallel with replay development. Add live candle streaming and paper workflows once the feed and recovery contracts are ready. Test run state and cash reservations through order rejections, partial fills, reconnects, and failed writes.
6. Verify the integrated product on a private, single-instance deployment with GitHub sign-in. Run the app, paper worker, and TimescaleDB on one continuously available host independent of the trader's laptop. Exercise a fresh workspace with an empty data catalog, then import data and run a backtest. Verify live charts, paper operation, and paper-worker recovery. Restore an off-host backup onto a replacement host and verify saved backtests and paper account state. Use local Compose for development and integration checks. [Production deployment decision](adr/0006-single-host-production-with-off-host-backups.md)

## Strategy library rollout

Strategies and Backtest setup render configuration from the backend's [version-specific strategy definitions](adr/0007-backend-owned-strategy-definitions.md). Preserve existing SMA preset names and values on their original strategy version, and leave saved backtest records unchanged.

1. Route the existing compiled SMA strategy through the generic library, Backtest setup, and a saved result. Verify that existing presets still work and symbol baskets resolve to a fixed draft. When candle import moves into setup, verify that importing preserves the draft.
2. Run a second compiled strategy with different parameter fields, such as Bollinger mean reversion, through the same API and frontend without adding strategy-specific form code. This is the acceptance check for the generic path. The rotation and pairs examples in the prototype are not runnable strategies in this rollout.

### Backtests and Replay

Add more strategy implementations before choosing the first standalone Backtest API slice. Use those strategies' actual input and execution needs to define the launch contract; do not take the SMA request shape as the generic contract.

The existing replay endpoints and saved records remain available. Implement Backtests behind their own command and result APIs, with a run lifecycle independent of Replay. Do not drive Replay's advance or finish actions to produce a backtest result. Measure backtest start-to-result time using representative workloads with a known strategy, symbol pool, date range, and candle count. Sharing candle storage or stateless calculations does not make Replay a prerequisite.

### Generated strategy authoring

Keep a version-controlled Markdown authoring guide under the backend. It explains the NautilusTrader strategy contract, Rust source placement, versioned inputs and parameters, compiled build registration, and required replay fixtures. The generator uses this guide for authoring; the typed strategy definitions and verified worker artifacts remain the source of truth for runtime availability. Editing Markdown does not register a strategy.

Use the [repository build and deployment path](adr/0008-build-generated-strategies-outside-the-app.md) for generated strategies. The Strategies UI shows a generated card without a second approval step; this does not make the worker runnable before verification and deployment.

First add Generate to the reference design and write the backend authoring guide. The reference design uses mock data to demonstrate a recommendation, immediate library addition, build status, and a retryable failure. The guide distinguishes the implemented replay contract from the proposed NautilusTrader integration. Connect real generation only after two compiled strategies have been registered and exercised through the generic Strategies and Backtest setup path.

## Tools and ownership

| Purpose | Proposed technology | Product responsibility |
|---|---|---|
| Historical import | Python 3.12, uv, yfinance | Fetch completed historical candles locally and export the existing candle snapshot JSON format. Upload the snapshot to the dashboard for Rust validation, revision storage and gap reporting. Saved runs read their stored revisions. [yfinance download API](https://ranaroussi.github.io/yfinance/reference/api/yfinance.download.html) |
| Storage | PostgreSQL with TimescaleDB via SQLx | One database stores strategies, run events and results. Store immutable replay candles and correctable live candles in separate tables with a shared candle-series catalog. Preserve existing candle revision IDs when bringing saved data forward. The storage module owns SQL, migrations and transactions. Store cash as integer paise and prices as scaled integers with explicit precision. [Database ADR](adr/0004-local-timescaledb.md) |
| Internal interfaces | Rust domain records and candle snapshot JSON | The application calls storage operations such as reading a candle range or committing a replay step. Strategies and the simulator receive candle records and return events. Database paths, connections and rows stay inside storage. |
| Strategies and indicators | Cargo-built native Rust strategies | Traders write rules and submit orders through NautilusTrader. Store each evaluation's inputs and decision even when no order follows. Charts read the recorded indicator values. [Strategy authoring decision](adr/0003-rust-strategies-for-replay.md) |
| Simulated execution | NautilusTrader `v2.0.0rc10` Rust `BacktestEngine`, subject to fixture results | Advance simulated time, submit accepted intents, and translate execution events into run records. Label generated liquidity as simulated. Verify the installed version's bar matching against the product rules. [NautilusTrader backtesting documentation](https://nautilustrader.io/docs/latest/concepts/backtesting/) |
| Allocation, charges and analytics | Trend Buddy replay modules | Own strategy and run attribution, reservations, charge and settlement rules, equity at candle closes, benchmark and closed-trade statistics. Apply each simulator fill once. Keep these rules directly testable without the web app. |
| Application API | Axum, Tokio and Serde | Serve the built dashboard and same-origin HTTP/JSON queries and commands. Stream committed replay progress over SSE. On reconnect, the dashboard reloads committed run state. |
| Dashboard | Svelte, TypeScript, Vite and TradingView Lightweight Charts | Use Svelte state, browser `fetch` and `EventSource`, and plain CSS. Load charts only where needed. Use the approved design for navigation and event inspection. |
| Access | GitHub OAuth and a secure session cookie | Allow one configured GitHub account ID. Protect replay queries, commands, uploads and SSE with the same session. |
| Local deployment | Docker Compose with one app and one self-hosted PostgreSQL database with TimescaleDB Community Edition | Bind Axum to `0.0.0.0:$PORT`. Build the static UI and Rust executables into the image. Connect through `DATABASE_URL`. Production hosting is a separate decision. |
| Development and verification | Python 3.12 with uv and pytest, Rust with Cargo and cargo test | Test calculations against hand-calculated fixtures. Exercise import, replay, close and reopen using a disposable PostgreSQL database. |

## Module layout and adapter contracts

Define small interfaces around what the workflows need. Construct the concrete adapters in the Axum and worker entry points and pass them to the modules that use them. Provider and engine settings belong at startup. A replacement adapter should need changes only to its own implementation and startup wiring when it satisfies the same contract. Use NautilusTrader's separate market data and execution clients and its node-level lifecycle where they fit. [NautilusTrader architecture](https://nautilustrader.io/docs/latest/concepts/architecture/) · [NautilusTrader adapters](https://nautilustrader.io/docs/latest/concepts/adapters/)

| Seam | Interface and ownership |
|---|---|
| Market data | Historical readers supply ordered candles from pinned snapshot revisions. Live feed adapters supply normalized quotes, trades, candles, and feed status. Each feed adapter owns its credentials, subscriptions, provider IDs, and reconnect protocol. Describe which gaps and corrections it can detect and recover. A recorded feed can exercise the same live interface. |
| Trading runtime | The worker uses an interface for advancing market time, submitting checked order intents, and receiving execution events. The Nautilus integration registers native strategies and translates at the worker interface. Trend Buddy retains allocation, cash reservation, and run attribution rules. Native strategies use the Nautilus strategy API, so replacing the engine can require adapting those strategy artifacts. |
| Persistence | Expose operations such as reading a snapshot candle range, publishing a revision, and committing a replay step with its events and balances. The PostgreSQL adapter owns SQLx, migrations, transactions, and row mapping. Workflow modules use Trend Buddy records. |
| HTTP and progress | Axum translates HTTP requests into workflow queries and commands. It reads committed progress and delivers it over SSE. Workers own run state transitions and recovery. Reports consume committed records through the same storage interfaces. |

Specify ordering, errors, retry behavior, and recovery guarantees at each seam. Run the same workflow fixtures through interchangeable adapters and check that replay inputs, decisions, and results remain attributable to the provider and runtime used. Introduce a Rust trait when a second implementation or a test fixture needs the same interface. Within a process, use typed calls and the Nautilus node's existing routing where applicable.

## Replay worker

A backtest can run multiple trader-written Rust strategies together in one replay account. Axum starts a dedicated child process for the active replay. One replay runs at a time, with one worker, one clock and one order of events. Axum sends commands on stdin and receives progress on stdout using newline-delimited JSON. The worker commits transitions before reporting progress. Stepping one candle and running to completion use the same loop. Each strategy keeps its own allocation, orders and positions.

Cargo builds the trader's Rust strategy into a worker artifact. The dashboard selects a compiled strategy version and edits its parameters. Strategy code changes require a build. [Running Rust components](https://nautilustrader.io/docs/latest/concepts/rust/#running-rust-components)

Native strategies use NautilusTrader directly. Keep strategy loading and indicators, risk checks, execution, and reporting in separate modules. The risk module checks allocations and reserves cash. Execution records orders and fills. Reporting uses those events and candle closes to calculate equity and P&L. Pass records through calls within the worker so reporting can move to another process without changing strategy code.

## NautilusTrader integration proposal

Use NautilusTrader as the trading runtime for both historical replay and paper operation. Reuse native Rust strategies and indicators across both environments. The Nautilus kernel provides market data routing, order lifecycle, matching, runtime risk checks, and portfolio state. Trend Buddy owns the application API, saved runs, and the policies and records shown to the trader. [NautilusTrader architecture](https://nautilustrader.io/docs/latest/concepts/architecture/) · [Rust capabilities](https://nautilustrader.io/docs/latest/concepts/rust/)

| Area | Proposed integration |
|---|---|
| Historical replay | Read pinned PostgreSQL snapshot revisions into `BacktestEngine`. For stepping, feed complete timestamp batches and compare the results with a continuous run. Consider `BacktestNode` and its Parquet catalog if measured workloads need a separate batch research path. [Rust backtesting](https://nautilustrader.io/docs/latest/how_to/run_rust_backtest/) |
| Paper operation and live charts | Run one Rust `LiveNode` in a separate process for the shared paper account. Connect a data-only adapter for the selected NSE provider and use `SandboxExecutionClient` for simulated orders. Use a Nautilus data actor in the same node to publish completed candles and corrections to PostgreSQL. Axum streams committed chart updates. Adapter availability, correction handling, and recovery need validation. [Integration directory](https://nautilustrader.io/docs/latest/integrations/) · [Sandbox execution](https://nautilustrader.io/docs/rust-api-latest/nautilus_sandbox/execution/struct.SandboxExecutionClient.html) |
| Risk and accounting | Use Nautilus for engine-level validation and order and fill events. Route strategy order submissions through Trend Buddy's allocation, blocked cash, and run position checks before matching. Verify that native strategies cannot bypass those checks on supported submission paths. Use Nautilus portfolio values to reconcile Trend Buddy's charge, settlement, and attribution calculations. [Execution and risk](https://nautilustrader.io/docs/latest/concepts/execution/) |
| Persistence and recovery | Keep PostgreSQL authoritative for snapshot revisions, decisions, run history, and committed balances. Evaluate the Nautilus event store for engine diagnostics and restoration of engine-owned state. Its documented capture is asynchronous and streamed market data stays in the data catalog. Verify crash recovery with open orders, partial fills, and feed gaps before relying on it. [Event sourcing](https://nautilustrader.io/docs/latest/concepts/event_sourcing/) |

The previous AMD experiment used Rust crates pinned to `0.69.0`. Run the [replay adoption fixtures](#nautilustrader-adoption-test) on the chosen version, especially next-open market fills, touch-only limit bars, and missing minutes. Nautilus can process commands after strategy callbacks at the same market-data timestamp, so verify the boundary using the application's public order submission path. Verify paper fills and recovery with a recorded feed before adopting the sandbox for paper operation. [Backtest execution flow](https://nautilustrader.io/docs/latest/concepts/backtesting/execution-flow/)

## Replay and persistence contract

Replay size depends on the strategy and the trader's selected stock pool, interval and date range. Describe each benchmark with those settings, the strategy version and its warm-up history. The example strategy's benchmark does not set a product limit.

- The strategy chooses the order type and quantity, sets the price on a limit order, and decides how to handle fills or rejections. Trend Buddy passes those instructions to NautilusTrader unchanged after the required allocation, cash and share-ownership checks. The simulator executes market and limit orders under the run's recorded fill assumptions.
- Strategy authors call Trend Buddy once per decision to record the outcome, the reason and the input values their rule used. This includes a hold. If missing data prevents evaluation, the replay worker records the missing input and the skipped evaluation.
- Treat a one-minute candle as the interval starting at its timestamp. Build expected intervals from a versioned NSE session calendar in Asia/Kolkata. At a shared boundary, finish the preceding candles for all stocks, evaluate strategies in a recorded order, then process the next opening prices. This lets a pool-wide rule see all completed inputs and prevents it from seeing the next open while sizing an order.
- Give each replay one writer. Check account cash and strategy buying power together before reserving a buy. Persist each accepted transition with its events and resulting balances in one database transaction. Deduplicate retried writes by run and sequence. After interruption, recover the worker by replaying the pinned inputs and recorded trader commands up to the last committed step.
- Save strategy source and local helper modules by content hash. Retain the deploy-built worker artifact by hash in PostgreSQL, with its Cargo.lock, build target, toolchain and runtime compatibility metadata. Load verified artifacts into temporary storage when needed. Pin one snapshot revision per input candle series and record its warm-up and replay bounds. Pin the worker environment, simulator version, adjustment policy, calendar, strategy order, settings, charge schedule and fill assumptions. Corrected candles create a new revision. Repeated imports of identical candles reuse the existing revision.
- Allow the trader to save a range of completed live candles as an immutable snapshot revision for backtests. Subsequent feed corrections update live candle storage. A new capture can include those corrections.
- Give each decision, intent, order and fill a stable ID. Record the triggering candle and the candle used for execution separately. A persisted trace must explain a missing trade just as completely as a filled one.

## NautilusTrader adoption test

Run these with trader-written Rust strategies using the pinned NautilusTrader candidate. Submit orders through the same API traders use. Verify that an order exceeding the strategy's allocation is rejected before matching, even when the account can afford it. Verify the expected decisions, fills, charges and balances.

| Fixture | Passing observation |
|---|---|
| Shared account | Start with ₹2,000 split equally, with zero charges and slippage. On the same candle, A requests 10 shares and B requests 5 of the same stock. Both fill at the next open of ₹100. The account then shows 15 shares and ₹500 cash. Reject B's request to sell 6 because it owns 5. Stepping and running to completion produce the same event sequence. |
| Hold decision | A rule that buys only when the fast average exceeds the slow average sees values of 99 and 100. Opening the hold decision shows both values and the reason. The order history stays empty. |
| Close signal, next open | A crossover at close 100 followed by open 103 fills at 103 with zero slippage. A final-candle signal stays visible and unfilled. |
| Resting limit | At buy limit 100, open 102 and low 100 leave the order open. Low 99 permits a fill at 100. Open 98 uses the slipped open capped at 100. Mirror all three cases for sells. |
| Missing minute | In the saved Infosys sample, report 362 observed and 13 missing out of 375. An order due at the first missing open expires. A five-consecutive-candle rule records skipped evaluations until its window is complete. |
| Partial fill and attribution | Inject a simulated fill of 20 on a 100-share limit buy at ₹250. Debit ₹5,000 plus applicable charges and retain ₹20,000 plus estimated remaining charges. Reject another strategy's attempt to sell those shares. |
| Replay cutoff and repeatability | Cancel outstanding orders, release confirmed reservations and sell held shares at their last available close adjusted for slippage. Stepping, running to completion and reopening a saved run reproduce the same decisions, charges, fills and equity. |

Adopt NautilusTrader for replay if these fixtures pass with its public API and Trend Buddy's accounting rules. If a fixture requires replacing NautilusTrader's matching loop, save the failing trace and reconsider the simulator before connecting it to the dashboard.

## Decisions before financial results can be accepted

Each broker preset applies one published tariff to the selected dates as a pricing scenario. Replay rounds securities transaction tax using the session's volume-weighted average price by stock and the account's cumulative liability. Same-session trades can reclassify provisional delivery charges and show a charge credit on a later fill. The presets use the standard male primary-holder depository charges. Groww applies its delivery sell fee per transaction and waives its own part below ₹100. Net sale proceeds become available immediately in replay. A sale whose fees would put the entire replay account in debit stops the run. Contract-note and funds-statement reconciliation, the settlement calendar and broker buying credit are required for closer agreement with live accounts. [Broker cost research](research/broker-trading-costs.md)

Broker tariff results show itemized fill charges and net performance. A costed buy-and-hold benchmark requires applying the tariff to multi-share orders. Win rates require final trade-level attribution of daily charge adjustments, including adjustments posted after an earlier trade closed.

Version the charge schedule, daily rounding, and NSE settlement calendar. Pin the selected named simulation cost profile for a costed date without a verified tariff. Allocate shared account-day charges by applicable fill value and reconcile rounding against the single account charge. Track broker buying credit separately from settled cash and reconcile eligible proceeds without double counting. Reserve a market buy using the signal close, slippage, and estimated charges. Recheck the full cost at the actual open before matching and reject the order if funding is insufficient. The first import accepts declared regular sessions with raw or unknown adjustment. Corporate actions and exceptional sessions need their own policy before import support expands.

## Paper operation

Select a feed that satisfies the [paper operation requirements](SPEC.md#paper-operation) and choose the first supported NSE instrument. The paper worker design and recovery contracts remain open, including order arrival time, outstanding orders after a restart, and recovered fills. Design for quote and quantity freshness. Database health and feed readiness are separate signals.

Paper launch requires an explicit Zerodha, Groww, or None tariff. Persist the applied tariff version with the run and account for charges in reservations, fills, and net P&L. The recorded-feed gross-fill ledger is not a costed paper implementation.

Zerodha is the first broker connection. Market data provider selection remains independent; connecting Zerodha does not select a paper feed. Scope broker order reads to persisted orders that Trend Buddy submitted, identified by broker connection and broker order ID. Never infer order ownership from symbol, side, quantity, or time alone. Broker holdings are a separate read and may include positions from outside Trend Buddy.

### Zerodha connection and holdings

Set both `ZERODHA_API_KEY` and `ZERODHA_API_SECRET` on the backend and register the origin followed by `/api/broker/zerodha/callback` as the Kite Connect redirect URL. Leave both unset to disable the integration. Do not log callback query strings; they carry a short-lived Kite request token. The access token stays in server memory: reconnect after an app restart or broker session expiry.

The private API exposes `GET /api/broker/zerodha` for connection status, `POST /api/broker/zerodha/connect` to return the Kite login URL, and `DELETE /api/broker/zerodha` to revoke the session. Navigate to the returned URL from the signed-in workspace.

`GET /api/broker/zerodha/holdings` persists the latest successful demat holdings fetch in the database, keyed by broker and broker account. The response includes the broker, fetch time (not a valuation timestamp), and whether the response uses saved data. An empty successful fetch replaces the previous holdings; a failed fetch does not. During a refresh failure, use only the connected account's saved holdings. With no session, return the most recently synced holdings for the broker, if any. Disconnect, session expiry, and restart do not delete saved holdings or imply that they are live. Do not persist broker tokens with holdings. This does not add historical snapshots, funds balances, open positions, broker orders, market data, classifications, or fund weights.

## Shared contracts

### API documentation

Serve Swagger UI at `/api/docs` and its OpenAPI document at `/api/openapi.json` from Axum. Both use the existing workspace session middleware and local development access. Keep the document tied to the Rust routes and request and response types. Cover the application API's request bodies, errors, session requirements, and SSE response types. Interactive requests use the same origin and access rules as the app. Verify that signed-out production requests for the UI and document receive the same authorization response as other private API routes.

### Insights data and reports

Use an Insights market data source that covers a fixed set of NSE sector indices. Store observations with their source and market timestamp. Compute each rolling return in Rust using the latest usable index level and the closing level 1, 5, or 21 exchange sessions earlier. Count back from the current session when it has a usable observation and otherwise from the latest completed session with usable data. Expose the source, period, timestamps, and coverage to the UI. The existing replay snapshots and recorded paper feed are insufficient for a current sector heatmap.

Keep a server-side market data cache shared across visits. Measure its one-hour lifetime from the last successful refresh. Have the page check at cache expiry while open and check on entry or reload. Coalesce simultaneous requests for stale data into one refresh. A failed refresh leaves the last successful result available with a stale status and preserves its original timestamps. Keep the last successful fetch time distinct from the latest market observation time.

Persist the report brief and the brief revision used for each generated report. On initial usable data or a change to the data, automatically generate one report for that market data revision and the current brief. A successful refresh that returns the same observations reuses the latest report. Editing the brief saves it for the next automatic report and lets the trader explicitly request a report using the current data. Coalesce duplicate generation requests for the same market data and brief revisions. Give the generator the available observations and computed figures alongside the brief revision. Store the completed report with its input references and generation time. Keep report generation status independent of market data freshness so the page can show a fresh heatmap while a report is pending or failed.

### Domain records

- Key candles by instrument, interval, and timestamp within a snapshot revision. Store OHLCV, source, classification, and exact price and quantity precision. Instruments identify the symbol, venue, asset class, currencies, tick size, and lot size. Keep UTC conversion consistent and support range and latest-candle reads.
- Keep strategy versions, order intents, broker statuses, fills, positions, and portfolio snapshots distinct. Retain account, instrument, run, and event timestamps for attribution and reconstruction.
- Define versioned command, query, error, pagination, health, and event contracts. Define retry and deduplication behavior for messages crossing process or language boundaries. Keep local configuration overrides separate from defaults.
