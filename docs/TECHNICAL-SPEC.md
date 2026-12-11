# Trend Buddy technical specification

This spec describes how to build and host private historical replay and live paper operation. The [product specification](SPEC.md) defines the trading rules, and the [approved design](DESIGN.md) defines the screens.

## Current implementation

- The Svelte app shows a holding screen. The approved layouts are separate HTML prototypes. [Svelte entry point](../frontend/src/App.svelte) · [Design board](../designs/index.html#approved)
- Axum exposes `GET /api/health` and `POST /api/backtests/amd`. The AMD research endpoint uses NautilusTrader with synthetic or supplied SPY data. It returns entry orders and closed trades in USD. It does not provide the Infosys candle and decision stream, saved run identity, or replay positions and balances. [Application routes](../backend/src/main.rs) · [AMD request and result](../backend/src/amd.rs)
- Local Compose uses PostgreSQL 17 with TimescaleDB Community Edition. At startup, SQLx applies a migration for the candle-series catalog, historical snapshot tables and live candle hypertable. The import and capture writers still need to enforce immutable publication, including candle coverage and the series metadata used to interpret stored prices and quantities. [Candle migration](../backend/migrations/0001_candle_storage.sql)
- GitHub sign-in, snapshot revisions, saved backtests, progress streams, and paper commands are still to be built.

## Implementation order

Historical replay, live candlestick streaming, and paper operation are all required for launch. The steps below describe the order of integration.

1. Build Dashboard and the Compact record replay in Svelte using the approved design. Add or adapt a Rust endpoint for the Infosys replay contract. Verify cursor, event, and account behavior together, including independent chart timeframe changes.
2. Add compiled strategy and preset selection, snapshot import and coverage, backtest setup, and saved results and comparison. Test access control, overlapping imports, and failed writes. Check that reconnect restores the last committed state and that the same inputs reproduce a saved result.
3. Add paper workflows once the feed and recovery contracts are ready. Test run state and cash reservations through order rejections, partial fills, reconnects, and failed writes.

## Tools and ownership

| Purpose | Proposed technology | Responsibility in the first release |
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

## Replay worker

A backtest can run multiple trader-written Rust strategies together in one replay account. Axum starts a dedicated child process for the active replay. One replay runs at a time, with one worker, one clock and one order of events. Axum sends commands on stdin and receives progress on stdout using newline-delimited JSON. The worker commits transitions before reporting progress. Stepping one candle and running to completion use the same loop. Each strategy keeps its own allocation, orders and positions.

Cargo builds the trader's Rust strategy into a worker artifact. The dashboard selects a compiled strategy version and edits its parameters. Strategy code changes require a build. [Running Rust components](https://nautilustrader.io/docs/latest/concepts/rust/#running-rust-components)

Native strategies use NautilusTrader directly. Keep strategy loading and indicators, risk checks, execution, and reporting in separate modules. The risk module checks allocations and reserves cash. Execution records orders and fills. Reporting uses those events and candle closes to calculate equity and P&L. Pass records through calls within the worker so reporting can move to another process without changing strategy code.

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

Specify the charge schedule and rounding by effective date, proceeds settlement timing and how the account estimates cash to reserve for an open market buy. Verify native market-order behavior when the next open exceeds the reservation. Choose how the importer handles corporate actions and exceptional sessions. Each policy needs a worked example and a version in the run record. Real-money broker execution, sector exposure and MCP belong to later releases.

## Paper operation

Select a feed that satisfies the [paper operation requirements](SPEC.md#paper-operation) and choose the first supported NSE instrument. The paper worker design and recovery contracts remain open, including order arrival time, outstanding orders after a restart, and recovered fills. Design for quote and quantity freshness. Database health and feed readiness are separate signals.

## Shared contracts and future boundaries

- Key candles by instrument, interval, and timestamp within a snapshot revision. Store OHLCV, source, classification, and exact price and quantity precision. Instruments identify the symbol, venue, asset class, currencies, tick size, and lot size. Keep UTC conversion consistent and support range and latest-candle reads.
- Keep strategy versions, order intents, broker statuses, fills, positions, and portfolio snapshots distinct. Retain account, instrument, run, and event timestamps for attribution and reconstruction.
- Define versioned command, query, error, pagination, health, and event contracts. Define retry and deduplication behavior for messages crossing process or language boundaries. Keep local configuration overrides separate from defaults.
- For a later broker integration, keep provider-specific orders, lookup, holdings, balances, and error translation behind an adapter. The runner owns the lifecycle and recovery. Portfolio analytics consumes account snapshots and executions for holdings, watchlists, and sector analysis. Earlier rebuild notes proposed Python modules for these later features.
