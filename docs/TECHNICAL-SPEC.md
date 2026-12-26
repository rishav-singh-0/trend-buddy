# Trend Buddy technical specification

This spec describes how to build and host private historical backtesting and live paper operation. The [product specification](SPEC.md) defines the trading rules, and the [approved design](DESIGN.md) defines the screens.

## Current implementation

- Dashboard shows portfolio totals, a filterable holdings breakdown, deployed paper strategies, the Order Book, and recent backtests. Market Data reads the snapshot revision and session chosen for inspection. [Dashboard frontend specification](DASHBOARD-SPEC.md) · [Screen inventory](DESIGN.md#screen-inventory)
- Local Compose runs PostgreSQL 17 with TimescaleDB Community Edition. The retained migration defines the candle-series catalog, snapshot revisions and historical candles, and the live candle hypertable. App startup applies the migration to fresh databases and retains existing revision IDs. [Candle migration](../backend/migrations/0001_candle_storage.sql)
- The local NSE sample loader reads cached one-minute candles and instrument metadata. It writes snapshot revisions directly to PostgreSQL and reuses identical revisions on reruns. [Local NSE candle sample](../README.md#local-nse-candle-sample)
- The private workspace supports GitHub sign-in with one configured numeric account ID. Local Compose can run on loopback without GitHub configuration for development. Session expiry or logout invalidates access to private APIs.
- Market Data can register a new NSE equity during its first JSON upload, import a declared regular session, report gaps, and reopen the immutable revision.
- The Strategies library configures SMA and eight cash-equity research strategies from backend definitions. It saves versioned presets and can hand an immutable selection of parameters and symbols to Backtest setup. The two futures strategies remain research-only. The repository build discovers SMA, Opening Range Breakout, and Turn of the Month from their strategy crates. The shared worker loads pinned data and persists their runs; SMA uses NautilusTrader and the two observation-backed strategies retain their documented execution models. Legacy Replay run records and worker artifacts remain untouched.
- Recorded paper trading uses one persisted playback clock and quote budget across two compiled example strategies. The workflow covers IOC fills, fund reservations, gap and restart reconciliation, soft close and square-off. The bundled quote recording is synthetic. Its cash ledger uses gross fills and immediate simulated proceeds. Broker credit, fees, and the live feed adapter remain to be integrated.

## Implementation layers

Historical backtesting, live candlestick streaming, and paper operation are required end-product capabilities. The sequence below describes the order of integration and the checks at each layer. See the [product scope](SPEC.md#end-product-scope) for the complete set of confirmed capabilities.

For a multi-session backtest, select one immutable snapshot revision per symbol that covers the entire requested range. If the source data is supplied as separate daily files, publish the range as a single revision before creating the backtest.

The backend resolves the pinned **exchange trading calendar** before reading candles. An NSE cash-equity range declaration gives each date a `regular`, `closed`, or `special` entry. A special entry supplies the exchange-published normal-market window or ordered windows using `opensAt` and `closesAt` in Asia/Kolkata (`HH:MM`), backed by the calendar's source reference. Separate windows preserve an intraday trading halt without recording it as missing data or creating a new trading date for fees. For example, NSE/CMTR/54023 sets 24 October 2022 to 18:15–19:15 IST instead of the daytime session. A minute-start candle belongs to `[open, close)`: the 19:14 bar is the last, and a missing bar is a data gap, not a closure. A calendar determines when fills are possible; a strategy determines whether to participate. Auctions are not executable in this replay model. [Research and exchange circulars](research/nse-special-sessions.md)

Calendar corrections create new snapshot revisions. An existing archive can be republished without a candle re-upload using a calendar covering its entire date range. Publication refuses any out-of-window archive candle unless its exact timestamp and reason are supplied; the archive and exclusion audit remain available. All symbols in a pooled backtest use matching windows.

1. Verify the [backtest adoption fixtures](#nautilustrader-adoption-test) headlessly through the native strategy submission path. Use the labeled synthetic fixture with 362 of 375 candles for gap cases.
2. Connect candle storage to the standalone batch backtest API. Verify deterministic results from pinned inputs and preservation of existing candle revision IDs.
3. Complete the private backtest workspace with compiled strategy and preset selection, snapshot import and coverage, setup, saved results, comparison, and GitHub access. Test access control, overlapping imports, failed writes, and saved-run reproducibility.
4. Select the live feed in parallel with backtest development. Add live candle streaming and paper workflows once the feed and recovery contracts are ready. Test run state and cash reservations through order rejections, partial fills, reconnects, and failed writes.
5. Verify the integrated product on a private, single-instance deployment with GitHub sign-in. Run the app, paper worker, and TimescaleDB on one continuously available host independent of the trader's laptop. Exercise a fresh workspace with an empty data catalog, then import data and run a backtest. Verify live charts, paper operation, and paper-worker recovery. Restore an off-host backup onto a replacement host and verify saved backtests and paper account state. Use local Compose for development and integration checks. [Production deployment decision](adr/0006-single-host-production-with-off-host-backups.md)

## Strategy library rollout

Strategies and Backtest setup render configuration from the backend's [version-specific strategy definitions](adr/0007-backend-owned-strategy-definitions.md). Preserve existing SMA preset names and values on their original strategy version, and leave saved backtest records unchanged.

1. Route the existing compiled SMA strategy through the generic library, Backtest setup, and a saved result. Verify that existing presets still work and symbol baskets resolve to a fixed draft. When candle import moves into setup, verify that importing preserves the draft.
2. Run a second compiled strategy with different parameter fields, such as Bollinger mean reversion, through the same API and frontend without adding strategy-specific form code. This is the acceptance check for the generic path. The rotation and pairs examples in the prototype are not runnable strategies in this rollout.

### Standalone Backtests

Add more strategy implementations before choosing the first standalone Backtest API slice. Use those strategies' actual input and execution needs to define the launch contract; do not take the SMA request shape as the generic contract.

Implement Backtests behind their own command and result APIs. Run simulations in batches on the server and measure start-to-result time using representative workloads with a known strategy, symbol pool, date range, and candle count.

The first slice registers SMA as the validation adapter. The command pins a strategy/version, effective parameters, ordered stock pool with immutable candle revisions, cash and cost inputs, and the deployed binary checksum. A version-specific adapter validates and loads observations and returns a batch result; the worker owns queueing and atomic publication of the result and event stream. The optional named observations object is adapter-validated; SMA rejects it because this version only needs candles. A future event-driven strategy can require separate immutable input revisions rather than pretending those inputs are candle fields.

SMA reuses the verified native next-open market path without restoring Replay endpoints or cursors. This version uses one share per entry and adverse fixed slippage. Setup supports no charges, a fixed charge per fill, or a versioned Zerodha or Groww NSE cash-equity tariff. Fixed-charge and charge-free runs compare against whole shares with equal starting cash per symbol. Tariff runs settle and itemize strategy charges, but omit the benchmark and win rates until multi-share tariff calculations and final trade attribution are supported. A revision with a declared calendar uses the declared sessions; older archives without one disclose observed-session-only coverage. Runs interrupted by a restart are marked failed, with a same-build rerun available. Verified historical tariff schedules, durable build retention across upgrades, pre-range indicator warm-up, and execution adapters for the eight research strategies are not part of this first slice.

In a local debug build with disposable TimescaleDB, a cold SMA run with 2/7 lookbacks, one synthetic symbol, 261 sessions (97,875 one-minute candles), ₹100,000 starting cash, and zero costs took 10.85 seconds from submission to the saved result. It persisted 127,622 events. This is a measured fixture, not a production latency target.

### Generated strategy authoring

Keep a version-controlled Markdown authoring guide under the backend. It explains the NautilusTrader strategy contract, Rust source placement, versioned inputs and parameters, compiled build registration, and required backtest fixtures. The generator uses this guide for authoring; the typed strategy definitions and verified builds remain the source of truth for runtime availability. Editing Markdown does not register a strategy.

Use the [repository build and deployment path](adr/0008-build-generated-strategies-outside-the-app.md) for generated strategies. The Strategies UI shows a generated card without a second approval step; this does not make the strategy runnable before verification and deployment.

First add Generate to the reference design and write the backend authoring guide. The reference design uses mock data to demonstrate a recommendation, immediate library addition, build status, and a retryable failure. Connect real generation only after two compiled strategies have been registered and exercised through the generic Strategies and Backtest setup path.

## Tools and ownership

| Purpose | Proposed technology | Product responsibility |
|---|---|---|
| Historical import | Python 3.12, uv, yfinance | Fetch completed historical candles locally and export the existing candle snapshot JSON format. Upload the snapshot to the dashboard for Rust validation, revision storage and gap reporting. Saved runs read their stored revisions. [yfinance download API](https://ranaroussi.github.io/yfinance/reference/api/yfinance.download.html) |
| Storage | PostgreSQL with TimescaleDB via SQLx | One database stores strategies, run events and results. Store immutable historical candles and correctable live candles in separate tables with a shared candle-series catalog. Preserve existing candle revision IDs when bringing saved data forward. The storage module owns SQL, migrations and transactions. Store cash as integer paise and prices as scaled integers with explicit precision. [Database ADR](adr/0004-local-timescaledb.md) |
| Internal interfaces | Rust domain records and candle snapshot JSON | The application calls storage operations such as reading a candle range or committing a backtest result. Strategies and the simulator receive candle records and return events. Database paths, connections and rows stay inside storage. |
| Strategies and indicators | Cargo-built native Rust strategies | Traders write rules and submit orders through NautilusTrader. Store each evaluation's inputs and decision even when no order follows. Charts read the recorded indicator values. [Strategy authoring decision](adr/0003-rust-strategies-for-replay.md) |
| Simulated execution | NautilusTrader `v2.0.0rc10` Rust `BacktestEngine`, subject to fixture results | Advance simulated time, submit accepted intents, and translate execution events into run records. Label generated liquidity as simulated. Verify the installed version's bar matching against the product rules. [NautilusTrader backtesting documentation](https://nautilustrader.io/docs/latest/concepts/backtesting/) |
| Allocation, charges and analytics | Trend Buddy simulation modules | Own strategy and run attribution, reservations, charge and settlement rules, equity at candle closes, benchmark and closed-trade statistics. Apply each simulator fill once. Keep these rules directly testable without the web app. |
| Application API | Axum, Tokio and Serde | Serve the built dashboard and same-origin HTTP/JSON queries and commands. For streaming workflows, send only committed progress. On reconnect, the dashboard reloads committed run state. |
| Dashboard | Svelte, TypeScript, Vite and TradingView Lightweight Charts | Use Svelte state, browser `fetch` and `EventSource`, and plain CSS. Load charts only where needed. Use the approved design for navigation and event inspection. |
| Access | GitHub OAuth and a secure session cookie | Allow one configured GitHub account ID. Protect run queries, commands, uploads and SSE with the same session. |
| Local deployment | Docker Compose with one app and one self-hosted PostgreSQL database with TimescaleDB Community Edition | Bind Axum to `0.0.0.0:$PORT`. Build the static UI and Rust executables into the image. Connect through `DATABASE_URL`. Production hosting is a separate decision. |
| Development and verification | Python 3.12 with uv and pytest, Rust with Cargo and cargo test | Test calculations against hand-calculated fixtures. Exercise import, backtest, close and reopen using a disposable PostgreSQL database. |

## Module layout and adapter contracts

Define small interfaces around what the workflows need. Construct the concrete adapters in the Axum and worker entry points and pass them to the modules that use them. Provider and engine settings belong at startup. A replacement adapter should need changes only to its own implementation and startup wiring when it satisfies the same contract. Use NautilusTrader's separate market data and execution clients and its node-level lifecycle where they fit. [NautilusTrader architecture](https://nautilustrader.io/docs/latest/concepts/architecture/) · [NautilusTrader adapters](https://nautilustrader.io/docs/latest/concepts/adapters/)

| Seam | Interface and ownership |
|---|---|
| Market data | Historical readers supply ordered candles from pinned snapshot revisions. Live feed adapters supply normalized quotes, trades, candles, and feed status. Each feed adapter owns its credentials, subscriptions, provider IDs, and reconnect protocol. Describe which gaps and corrections it can detect and recover. A recorded feed can exercise the same live interface. |
| Trading runtime | The worker uses an interface for advancing market time, submitting checked order intents, and receiving execution events. The Nautilus integration registers native strategies and translates at the worker interface. Trend Buddy retains allocation, cash reservation, and run attribution rules. Native strategies use the Nautilus strategy API, so replacing the engine can require adapting those strategy artifacts. |
| Persistence | Expose operations such as reading a snapshot candle range, publishing a revision, and committing a backtest result with its events and balances. The PostgreSQL adapter owns SQLx, migrations, transactions, and row mapping. Workflow modules use Trend Buddy records. |
| HTTP and progress | Axum translates HTTP requests into workflow queries and commands. It reads committed progress and delivers it over SSE. Workers own run state transitions and recovery. Reports consume committed records through the same storage interfaces. |

Specify ordering, errors, retry behavior, and recovery guarantees at each seam. Run the same workflow fixtures through interchangeable adapters and check that backtest inputs, decisions, and results remain attributable to the provider and runtime used. Introduce a Rust trait when a second implementation or a test fixture needs the same interface. Within a process, use typed calls and the Nautilus node's existing routing where applicable.

## NautilusTrader integration proposal

Use NautilusTrader as the trading runtime for both historical backtesting and paper operation. Reuse native Rust strategies and indicators across both environments. The Nautilus kernel provides market data routing, order lifecycle, matching, runtime risk checks, and portfolio state. Trend Buddy owns the application API, saved runs, and the policies and records shown to the trader. [NautilusTrader architecture](https://nautilustrader.io/docs/latest/concepts/architecture/) · [Rust capabilities](https://nautilustrader.io/docs/latest/concepts/rust/)

| Area | Proposed integration |
|---|---|
| Historical backtesting | Read pinned PostgreSQL snapshot revisions into `BacktestEngine`. Consider `BacktestNode` and its Parquet catalog if measured workloads need a separate batch research path. [Rust backtesting](https://nautilustrader.io/docs/latest/how_to/run_rust_backtest/) |
| Paper operation and live charts | Run one Rust `LiveNode` in a separate process for the shared paper account. Connect a data-only adapter for the selected NSE provider and use `SandboxExecutionClient` for simulated orders. Use a Nautilus data actor in the same node to publish completed candles and corrections to PostgreSQL. Axum streams committed chart updates. Adapter availability, correction handling, and recovery need validation. [Integration directory](https://nautilustrader.io/docs/latest/integrations/) · [Sandbox execution](https://nautilustrader.io/docs/rust-api-latest/nautilus_sandbox/execution/struct.SandboxExecutionClient.html) |
| Risk and accounting | Use Nautilus for engine-level validation and order and fill events. Route strategy order submissions through Trend Buddy's allocation, blocked cash, and run position checks before matching. Verify that native strategies cannot bypass those checks on supported submission paths. Use Nautilus portfolio values to reconcile Trend Buddy's charge, settlement, and attribution calculations. [Execution and risk](https://nautilustrader.io/docs/latest/concepts/execution/) |
| Persistence and recovery | Keep PostgreSQL authoritative for snapshot revisions, decisions, run history, and committed balances. Evaluate the Nautilus event store for engine diagnostics and restoration of engine-owned state. Its documented capture is asynchronous and streamed market data stays in the data catalog. Verify crash recovery with open orders, partial fills, and feed gaps before relying on it. [Event sourcing](https://nautilustrader.io/docs/latest/concepts/event_sourcing/) |

The previous AMD experiment used Rust crates pinned to `0.69.0`. Run the [backtest adoption fixtures](#nautilustrader-adoption-test) on the chosen version, especially next-open market fills, touch-only limit bars, and missing minutes. Nautilus can process commands after strategy callbacks at the same market-data timestamp, so verify the boundary using the application's public order submission path. Verify paper fills and recovery with a recorded feed before adopting the sandbox for paper operation. [Backtest execution flow](https://nautilustrader.io/docs/latest/concepts/backtesting/execution-flow/)

## Backtest and persistence contract

Backtest size depends on the strategy and the trader's selected stock pool, interval and date range. Describe each benchmark with those settings, the strategy version and its warm-up history. The example strategy's benchmark does not set a product limit.

- The strategy chooses the order type and quantity, sets the price on a limit order, and decides how to handle fills or rejections. Trend Buddy passes those instructions to NautilusTrader unchanged after the required allocation, cash and share-ownership checks. The simulator executes market and limit orders under the run's recorded fill assumptions.
- Strategy authors call Trend Buddy once per decision to record the outcome, the reason and the input values their rule used. This includes a hold. If missing data prevents evaluation, the simulator records the missing input and the skipped evaluation.
- Treat a one-minute candle as the interval starting at its timestamp. Build expected intervals from a versioned NSE session calendar in Asia/Kolkata. At a shared boundary, finish the preceding candles for all stocks, evaluate strategies in a recorded order, then process the next opening prices. This lets a pool-wide rule see all completed inputs and prevents it from seeing the next open while sizing an order.
- Give each backtest one writer. Check account cash and strategy buying power together before reserving a buy. Deduplicate retried writes by run and sequence. Use the pinned inputs for deterministic recovery.
- Record the exact compiled build, snapshot revisions and warm-up bounds, simulator version, adjustment policy, calendar, strategy order, settings, charge schedule, and fill assumptions. Corrected candles create a new revision. Repeated imports of identical candles reuse the existing revision.
- Allow the trader to save a range of completed live candles as an immutable snapshot revision for backtests. Subsequent feed corrections update live candle storage. A new capture can include those corrections.
- Give each decision, intent, order and fill a stable ID. Record the triggering candle and the candle used for execution separately. A persisted trace must explain a missing trade just as completely as a filled one.

## NautilusTrader adoption test

Run these with trader-written Rust strategies using the pinned NautilusTrader candidate. Submit orders through the same API traders use. Verify that an order exceeding the strategy's allocation is rejected before matching, even when the account can afford it. Verify the expected decisions, fills, charges and balances.

| Fixture | Passing observation |
|---|---|
| Shared account | Start with ₹2,000 split equally, with zero charges and slippage. On the same candle, A requests 10 shares and B requests 5 of the same stock. Both fill at the next open of ₹100. The account then shows 15 shares and ₹500 cash. Reject B's request to sell 6 because it owns 5. Identical inputs produce the same event sequence. |
| Hold decision | A rule that buys only when the fast average exceeds the slow average sees values of 99 and 100. Opening the hold decision shows both values and the reason. The order history stays empty. |
| Close signal, next open | A crossover at close 100 followed by open 103 fills at 103 with zero slippage. A final-candle signal stays visible and unfilled. |
| Resting limit | At buy limit 100, open 102 and low 100 leave the order open. Low 99 permits a fill at 100. Open 98 uses the slipped open capped at 100. Mirror all three cases for sells. |
| Missing minute | In the saved Infosys sample, report 362 observed and 13 missing out of 375. An order due at the first missing open expires. A five-consecutive-candle rule records skipped evaluations until its window is complete. |
| Partial fill and attribution | Inject a simulated fill of 20 on a 100-share limit buy at ₹250. Debit ₹5,000 plus applicable charges and retain ₹20,000 plus estimated remaining charges. Reject another strategy's attempt to sell those shares. |
| Backtest cutoff and repeatability | Cancel outstanding orders, release confirmed reservations and sell held shares at their last available close adjusted for slippage. Rerunning with the same inputs reproduces the same decisions, charges, fills and equity. |

Adopt NautilusTrader for backtesting if these fixtures pass with its public API and Trend Buddy's accounting rules. If a fixture requires replacing NautilusTrader's matching loop, save the failing trace and reconsider the simulator before connecting it to the dashboard.

## Decisions before financial results can be accepted

A built-in broker profile applies a published tariff to the selected dates as a pricing scenario. Validate fees against the reference broker and distinguish historical cost assumptions from live account charges. [Broker cost research](research/broker-trading-costs.md)

Broker tariff results show itemized fill charges and net performance. A costed buy-and-hold benchmark requires applying the tariff to multi-share orders. Win rates require final trade-level attribution of daily charge adjustments, including adjustments posted after an earlier trade closed.

Version the charge schedule, daily rounding, and NSE settlement calendar. Pin the selected named simulation cost profile for a costed date without a verified tariff. Allocate shared account-day charges by applicable fill value and reconcile rounding against the single account charge. Track broker buying credit separately from settled cash and reconcile eligible proceeds without double counting. Reserve a market buy using the signal close, slippage, and estimated charges. Recheck the full cost at the actual open before matching and reject the order if funding is insufficient. Candle import accepts declared regular and special normal-market sessions with raw or unknown adjustment. Corporate actions and auction execution remain separate concerns.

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

Use an Insights market data source that covers a fixed set of NSE sector indices. Store observations with their source and market timestamp. Compute each rolling return in Rust using the latest usable index level and the closing level 1, 5, or 21 exchange sessions earlier. Count back from the current session when it has a usable observation and otherwise from the latest completed session with usable data. Expose the source, period, timestamps, and coverage to the UI. The existing candle snapshots and recorded paper feed are insufficient for a current sector heatmap.

Keep a server-side market data cache shared across visits. Measure its one-hour lifetime from the last successful refresh. Have the page check at cache expiry while open and check on entry or reload. Coalesce simultaneous requests for stale data into one refresh. A failed refresh leaves the last successful result available with a stale status and preserves its original timestamps. Keep the last successful fetch time distinct from the latest market observation time.

Persist the report brief and the brief revision used for each generated report. On initial usable data or a change to the data, automatically generate one report for that market data revision and the current brief. A successful refresh that returns the same observations reuses the latest report. Editing the brief saves it for the next automatic report and lets the trader explicitly request a report using the current data. Coalesce duplicate generation requests for the same market data and brief revisions. Give the generator the available observations and computed figures alongside the brief revision. Store the completed report with its input references and generation time. Keep report generation status independent of market data freshness so the page can show a fresh heatmap while a report is pending or failed.

### Domain records

- Key candles by instrument, interval, and timestamp within a snapshot revision. Store OHLCV, source, classification, and exact price and quantity precision. Instruments identify the symbol, venue, asset class, currencies, tick size, and lot size. Keep UTC conversion consistent and support range and latest-candle reads.
- Keep strategy versions, order intents, broker statuses, fills, positions, and portfolio snapshots distinct. Retain account, instrument, run, and event timestamps for attribution and reconstruction.
- Define versioned command, query, error, pagination, health, and event contracts. Define retry and deduplication behavior for messages crossing process or language boundaries. Keep local configuration overrides separate from defaults.

### Turn-of-the-month observation file

Attach a JSON object in Backtest setup. The file is copied into the immutable run inputs alongside the raw NIFTYBEES candle revision. It is not a request to fetch market data. Use documented exchange publications and actual daily traded value; the following is a format example, not a runnable dataset:

```json
{
  "source": "References for the exchange calendars, ETF turnover and corporate actions",
  "calendars": [
    {
      "publishedAt": "2025-01-01T00:00:00Z",
      "through": "2025-03-31",
      "sessions": [
        { "date": "2025-01-02", "shortened": false },
        { "date": "2025-01-03", "shortened": false }
      ]
    }
  ],
  "turnoverPaise": { "2025-01-02": 1000000000, "2025-01-03": 1100000000 },
  "actionsVerifiedFrom": "2025-01-01",
  "actionsVerifiedThrough": "2025-03-31",
  "splitDates": [],
  "distributions": []
}
```

- **Calendars:** ordered publication timestamps with a full, sorted session list for each revision, including shortened sessions but not closed dates. At each open the simulator uses only the latest publication available at that instant. Include the previous 20 sessions and declare coverage through the end of the following month. Use the actual realized regular-session calendar for the *candle import*, not a final calendar retroactively substituted for the publications.
- **Turnover:** actual daily traded value, in paise, for all required previous sessions, including warm-up before the run. The current day's turnover cannot size its opening trade.
- **Actions:** attest the investigated date range, supply split or consolidation dates in `splitDates`, and record distributions as `{ "exDate": "YYYY-MM-DD", "paymentDate": "YYYY-MM-DD", "paisePerUnit": 0 }` with a positive amount. Include an empty array only if no events occurred. The model rejects splits and consolidations within the run. Distribution entitlement is booked before trading on the ex-date, and cash is spendable only after the payment date.
- **Execution:** uses the regular opening minute with traded volume, whole units, optional fixed charge, and adverse per-unit slippage. A missed entry is not chased. A missed exit waits for the next tradable regular open. The report marks holdings and receivables still open rather than fabricating a closing fill. Cash earns no interest. The 10th-session control uses the same holding length and sizing rules; buy and hold uses the first tradable opening.

### Opening Range Breakout observation file

Select raw one-minute snapshots with declared regular NSE session calendars. Each snapshot must cover both the scored dates and the warm-up starting at `historyFrom`. Attach a JSON file in Backtest setup, using this shape:

```json
{
  "source": "References for historical Nifty 100 membership, exchange series, exclusions and daily traded value",
  "historyFrom": "2025-01-01",
  "stocks": {
    "ACC": {
      "2025-01-01": { "eligible": true, "action": false, "turnoverPaise": 15000000000 }
    }
  }
}
```

The dates and values above illustrate the format, not verified ACC observations. Supply a row for every regular session of every selected symbol. Set `eligible` only for stocks that qualified on that date (historical Nifty 100 membership, regular EQ, and no known disruption), and mark corporate-action dates separately. Supply actual traded value, not a close × volume approximation. Sizing uses the trailing 20 completed days' median traded value and the configured count of valid prior same-slot observations; warm-up never contributes to results.

The simulator builds five-minute bars from complete one-minute slots, ranks simultaneous signals by volume multiple, and attempts entry only at the scheduled next open. The OHLCV model resolves the stop before the target when both are touched in a complete slot. Target fills require a trade-through proxy, not just a touch. An incomplete slot cannot confirm a bracket fill; the position remains visible. Flatten attempts use the first subsequent traded minute, and a position may remain open at test end. The report includes the same test with the signal's volume filter switched off, while retaining liquidity sizing limits. This model supports fixed costs and adverse slippage, not broker tariffs, order-book simulation, or live orders.
