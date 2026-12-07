# Trend Buddy technical specification

Working specification for private hosted historical replay, 8 December 2026. The rebuild uses a Rust application, PostgreSQL and a local Python candle importer. NautilusTrader remains conditional on the replay fixtures below. The workflows come from the [product specification](SPEC.md).

## Tools and ownership

| Purpose | Proposed technology | Responsibility in the first release |
|---|---|---|
| Historical import | Python 3.12, uv, yfinance | Fetch completed historical candles locally and export the existing candle snapshot JSON format. Upload the snapshot to the dashboard for Rust validation, revision storage and gap reporting. Saved runs read their stored revisions. [yfinance download API](https://ranaroussi.github.io/yfinance/reference/api/yfinance.download.html) |
| Storage | PostgreSQL via SQLx | PostgreSQL stores candle revisions, strategies, run events and results. Preserve existing candle revision IDs when bringing saved data forward. The storage module owns SQL, migrations and transactions. Store cash as integer paise and prices as scaled integers with explicit precision. |
| Internal interfaces | Rust domain records and candle snapshot JSON | The application calls storage operations such as reading a candle range or committing a replay step. Strategies and the simulator receive candle records and return events. Database paths, connections and rows stay inside storage. |
| Strategies and indicators | Cargo-built native Rust strategies | Traders write rules and submit orders through NautilusTrader. Store each evaluation's inputs and decision even when no order follows. Charts read the recorded indicator values. [Strategy authoring decision](adr/0003-rust-strategies-for-replay.md) |
| Simulated execution | NautilusTrader `v2.0.0rc10` Rust `BacktestEngine`, subject to fixture results | Advance simulated time, submit accepted intents, and translate execution events into run records. Label generated liquidity as simulated. Verify the installed version's bar matching against the product rules. [NautilusTrader backtesting documentation](https://nautilustrader.io/docs/latest/concepts/backtesting/) |
| Allocation, charges and analytics | Trend Buddy replay modules | Own strategy and run attribution, reservations, charge and settlement rules, equity at candle closes, benchmark and closed-trade statistics. Apply each simulator fill once. Keep these rules directly testable without the web app. |
| Application API | Axum, Tokio and Serde | Serve the built dashboard and same-origin HTTP/JSON queries and commands. Stream committed replay progress over SSE. On reconnect, the dashboard reloads committed run state. |
| Dashboard | Svelte, TypeScript, Vite and TradingView Lightweight Charts | Use Svelte state, browser `fetch` and `EventSource`, and plain CSS. Load charts only where needed. Open on strategy balances and P&L, and inspect a candle to see inputs, decisions, orders and fills. |
| Access | GitHub OAuth and a secure session cookie | Allow one configured GitHub account ID. Protect replay queries, commands, uploads and SSE with the same session. |
| Deployment | One Docker web service on Render and managed Render Postgres | Bind Axum to `0.0.0.0:$PORT`. Build the static UI and Rust executables into the image. Connect to PostgreSQL through the internal `DATABASE_URL`. |
| Development and verification | Python 3.12 with uv and pytest, Rust with Cargo and cargo test | Test calculations against hand-calculated fixtures. Exercise import, replay, close and reopen using a disposable PostgreSQL database. |

## Replay worker

The first release runs multiple trader-written Rust strategies together in one simulated account. Axum starts a dedicated child process for the active replay. One replay runs at a time, with one worker, one clock and one order of events. Axum sends commands on stdin and receives progress on stdout using newline-delimited JSON. The worker commits transitions before reporting progress. Stepping one candle and running to completion use the same loop. Each strategy keeps its own allocation, orders and positions.

Cargo builds the trader's Rust strategy into a worker artifact. The dashboard selects a compiled strategy version and edits its parameters. Strategy code changes require a build. [Running Rust components](https://nautilustrader.io/docs/latest/concepts/rust/#running-rust-components)

Keep strategy loading and indicator calculations, order checks and reservations, simulated execution, and performance reporting in separate modules. Native strategies use NautilusTrader directly. The risk module owns allocation checks and reservations. The execution module records order and fill events. The reporting module consumes those events and candle closes to calculate equity and P&L. Pass these records between modules through in-process calls within a worker so reporting can later move to another process without changing strategy code.

## Replay and persistence contract

Replay size depends on the strategy and the trader's selected stock pool, interval and date range. Describe each benchmark with those settings, the strategy version and its warm-up history. The example strategy's benchmark does not set a product limit.

- The strategy chooses the order type and quantity, sets the price on a limit order, and decides how to handle fills or rejections. Trend Buddy passes those instructions to NautilusTrader unchanged after the required allocation, cash and share-ownership checks. The simulator executes market and limit orders under the run's recorded fill assumptions.
- Strategy authors call Trend Buddy once per decision to record the outcome, the reason and the input values their rule used. This includes a hold. If missing data prevents evaluation, the replay worker records the missing input and the skipped evaluation.
- Treat a one-minute candle as the interval starting at its timestamp. Build expected intervals from a versioned NSE session calendar in Asia/Kolkata. At a shared boundary, finish the preceding candles for all stocks, evaluate strategies in a recorded order, then process the next opening prices. This lets a pool-wide rule see all completed inputs and prevents it from seeing the next open while sizing an order.
- Give each replay one writer. Check account cash and strategy buying power together before reserving a buy. Persist each accepted transition with its events and resulting balances in one database transaction. Deduplicate retried writes by run and sequence. After interruption, recover the worker by replaying the pinned inputs and recorded trader commands up to the last committed step.
- Save strategy source and local helper modules by content hash. Retain the deploy-built worker artifact by hash in PostgreSQL, with its Cargo.lock, build target, toolchain and runtime compatibility metadata. Load verified artifacts into temporary storage when needed. Pin the worker environment, simulator version, dataset revision including warm-up, adjustment policy, calendar, strategy order, settings, charge schedule and fill assumptions. Corrected candles create a new revision. Repeated imports of identical candles reuse the existing revision.
- Give each decision, intent, order and fill a stable ID. Record the triggering candle and the candle used for execution separately. A persisted trace must explain a missing trade just as completely as a filled one.

## NautilusTrader adoption test

Run these with trader-written Rust strategies using the pinned NautilusTrader candidate. Submit orders through the same API traders use. Verify that an order exceeding the strategy's allocation is rejected before matching, even when the account can afford it. Verify the expected decisions, fills, charges and balances.

| Fixture | Passing observation |
|---|---|
| Shared account | Start with ₹2,000 split equally, zero charges and zero slippage. On the same candle strategy A requests 10 shares and strategy B requests 5 of the same stock. Both fill at the next open of ₹100. The account then shows 15 shares and ₹500 cash. Strategy B's request to sell 6 is rejected because it owns 5. Stepping and running to completion produce the same event sequence. |
| Hold decision | A rule that buys only when the fast average exceeds the slow average sees values of 99 and 100. Inspecting that candle shows a hold, both values and the reason. The order history stays empty. |
| Close signal, next open | A crossover at close 100 followed by open 103 fills at 103 with zero slippage. A final-candle signal stays visible and unfilled. |
| Resting limit | At buy limit 100, open 102 and low 100 leave the order open. Low 99 permits a fill at 100. Open 98 uses the slipped open capped at 100. Mirror all three cases for sells. |
| Missing minute | In the saved Infosys sample, report 362 observed and 13 missing out of 375. An order due at the first missing open expires. A five-consecutive-candle rule records skipped evaluations until its window is complete. |
| Partial fill and attribution | Inject a simulated fill of 20 on a 100-share limit buy at ₹250. Debit ₹5,000 plus applicable charges and retain ₹20,000 plus estimated remaining charges. Reject another strategy's attempt to sell those shares. |
| Replay cutoff and repeatability | Cancel outstanding orders, release confirmed reservations and sell held shares at their last available close adjusted for slippage. Stepping, running to completion and reopening a saved run reproduce the same decisions, charges, fills and equity. |

Adopt NautilusTrader if these fixtures pass using its public API and Trend Buddy's stated accounting responsibilities. If a fixture requires replacing the engine's matching loop, record the failing trace and revisit the simulator choice before wiring it into the dashboard.

## Decisions before financial results can be accepted

Specify the charge schedule and rounding by effective date, proceeds settlement timing and how the account estimates cash to reserve for an open market buy. Verify native market-order behavior when the next open exceeds the reservation. Choose how the importer handles corporate actions and exceptional sessions. Each policy needs a worked example and a version in the run record. Live feeds, broker execution, sector exposure and MCP belong to later releases.
