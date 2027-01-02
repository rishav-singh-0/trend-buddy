# Trend Buddy technical specification

This spec describes how to build and host private historical backtesting and live paper operation. The [product specification](SPEC.md) defines the trading rules, and the [approved design](DESIGN.md) defines the screens.

## Current implementation

- Dashboard shows portfolio totals, a filterable holdings breakdown, deployed paper strategies, the Order Book, and recent backtests. [Dashboard frontend specification](DASHBOARD-SPEC.md) · [Screen inventory](DESIGN.md#screen-inventory)
- Local Compose runs PostgreSQL 17 with TimescaleDB Community Edition. The retained migration defines the candle-series catalog, snapshot revisions and historical candles, and the live candle hypertable. App startup applies the migration to fresh databases and retains existing revision IDs. [Candle migration](../backend/migrations/0001_candle_storage.sql)
- The local NSE sample loader reads cached one-minute candles and instrument metadata. It writes snapshot revisions directly to PostgreSQL and reuses identical revisions on reruns. [Local NSE candle sample](../README.md#local-nse-candle-sample)
- The private workspace supports GitHub sign-in with one configured numeric account ID. Local Compose can run on loopback without GitHub configuration for development. Session expiry or logout invalidates access to private APIs.
- Backtest setup can register a new NSE equity during its first JSON upload and shows coverage gaps that block a run. The API retains access to immutable snapshot revisions.
- The Strategies library configures SMA and eight cash-equity research strategies from backend definitions. It saves versioned presets and can hand an immutable selection of parameters and symbols to Backtest setup. The two futures strategies remain research-only. The repository build discovers SMA, Opening Range Breakout, and Turn of the Month from their strategy crates. The shared worker loads pinned data and persists their runs; SMA uses NautilusTrader and the two observation-backed strategies retain their documented execution models. Legacy Replay run records and worker artifacts remain untouched.
- Recorded paper trading uses one persisted playback clock and quote budget across two compiled example strategies. The workflow covers IOC fills, fund reservations, gap and restart reconciliation, soft close and square-off. The bundled quote recording is synthetic. The account applies one simulation tariff across strategies, with immediate net proceeds. Live broker settlement, production feed qualification and real broker execution remain open.

## Deployment targets

The [hosting decision](adr/0011-local-workspace-remote-live-runner.md) separates the local Rust modular monolith from a minimal remote live runner. The current full-stack Compose deployment does not implement that split. Local modules call each other directly. Only commands, deployment inputs, status and execution records cross the workspace–runner interface; the runner connects directly to its required feeds and broker.

### Native strategy lifecycle

Follow [ADR 0012](adr/0012-native-nautilus-first.md). Register native Rust strategies directly with NautilusTrader. Both handwritten and generated strategies use its callbacks, order types and submission methods. Do not require an application-specific decision format for execution. Record explanations separately. Pin each deployment’s build and parameters at confirmation.

Compile verified strategies into the runner. Register one in-process NautilusTrader strategy instance per deployment with a distinct identity and its own state for the entire stock pool. Use native lifecycle and event routing. Ship strategy code changes through the runner update workflow. Parameter changes for a new deployment require no compilation.

For a recoverable strategy error, pause the affected instance and continue monitoring orders. A fatal process failure interrupts every hosted deployment. After systemd restarts the remote runner, block submissions and reconcile all affected accounts, including broker fills during downtime. Recreate each affected strategy using its pinned build from its original configuration without strategy checkpoints. Recalculate indicators, counters and signals from the original warm-up inputs and ordered observations, decisions and execution events through the last confirmed input. Include updates received during recovery. Compare reconstructed decisions with committed ones. If required inputs are missing, revised or out of sequence, or decisions diverge, keep the deployment paused. Do not submit orders while rebuilding state. Resume only a previously running deployment after state, positions, orders and reservations reconcile with the broker or paper ledger and required inputs are fresh. Preserve user pauses, closing states and any pending feed-gap review. If recovery cannot be verified or crashes repeat, stop retrying and persist a **Needs attention** incident.

Verify with real submissions disabled: start two multi-stock deployments of the same build and check independent state. Exercise a strategy failure and a runtime restart separately. Compare the next decision after recovery with an uninterrupted control run. Verify that a missing input blocks recovery, that a confirmed partial fill survives without duplicate submission, and that unresolved position ownership leaves the deployment paused with a visible reason. Verify that an isolated strategy error leaves other instances running, while a runner restart recovers all affected deployments. Never substitute another build or resubmit an outstanding order on recovery.

### Remote runner provisioning

The provisioning CLI prepares the service account, persistent storage, SSH access and systemd unit, installs the initial verified binary and checks readiness. It does not enable trading. The local backend handles subsequent connection tests, health and log queries, and release management over SSH. Expose these operations in Settings, not a general remote shell. Redact credentials and tokens from logs. Keep trading commands in Deploy.

### Remote runner updates

Use one repository build command for GitHub Actions and local Docker builds on the Mac. Local builds must not require a GitHub workflow, artifact or approval. Both paths target the server’s Linux architecture, use the same locked dependencies and tests, and produce a native binary plus a manifest identifying source revision, target, included strategy builds and binary digest. Neither build path needs broker credentials or permission to activate a release.

The workspace accepts a verified Actions artifact or local build. Transfer it over SSH to a versioned release directory and verify it against the trusted build manifest before activation. Use one systemd unit under a dedicated unprivileged user, with automatic startup and restart on failure. Keep SQLite, credentials and configuration outside release directories.

Persist approval on the remote host against the verified binary digest and scheduled window. A replacement build requires new approval. Use the host scheduler so activation does not depend on an open SSH tunnel. Recheck the digest and trading calendar at activation. Coordinate with the runner to prevent new submissions during the final checks and handoff. Defer if a session is active, a deployment requires uninterrupted management, orders are outstanding or unresolved, or safety cannot be verified. Keep the current runner operating and report the blocker. Never cancel orders or flatten positions to install an update.

Before a planned restart, check compatibility with pinned strategy builds and stored state. Defer an incompatible update rather than replacing an active strategy. Stop the old process before starting the new one. Reconcile outstanding orders with the broker before resuming submissions. Keep the previous binary for rollback when the data format is compatible. Test restart and rollback with real submissions disabled, including an interrupted upload and a partially filled order.

### Remote runner connection

Configure at most one remote runner per workspace. Both Remote Paper and Live use that endpoint. Changing it does not transfer or stop existing deployments. Never redirect pending commands to a replacement host. The browser talks only to the local workspace. The app container must be able to reach the private tunnel endpoint without publishing the runner port on the host network. The backend uses HTTP over an SSH tunnel with host-key verification and a private local endpoint. Bind the runner HTTP listener to server loopback only. Keep command authorization and deployment limits independent of SSH authentication.

Use HTTP for commands and state queries, and SSE for committed events with durable event IDs. After a disconnect, resume from the last received ID or reload authoritative state if history is unavailable. Resolve uncertain commands by their original IDs; never replay a submission on reconnect. Verify that dropping the tunnel interrupts monitoring but not remote execution, and that the runner port is unreachable from the public network.

## Implementation layers

Historical backtesting, live candlestick streaming, and paper operation are required end-product capabilities. The sequence below describes the order of integration and the checks at each layer. See the [product scope](SPEC.md#end-product-scope) for the complete set of confirmed capabilities.

For a backtest, select dates and a stock pool. For every new backtest, check local coverage against the trading calendar and strategy requirements. Fetch only missing ranges from each instrument’s assigned historical source, revalidate coverage and pin the exact inputs before queueing. Return unresolved required gaps by instrument and time range without queueing a run. For a strategy that supports a partial pool, accept explicit confirmation of the exact reduced list. Revalidate the remaining ordered symbols and all required inputs before queueing. Never shrink the confirmed list again without review. Persist the original selection, tested selection and exclusion reasons. A shortfall in preferred pre-range warm-up candles neither blocks launch nor excludes a stock; still attempt to fetch them. Imports may cover separate days; the trader does not select or consolidate snapshot revisions.

The backend resolves the pinned **exchange trading calendar** before reading candles. An NSE cash-equity range declaration gives each date a `regular`, `closed`, or `special` entry. A special entry supplies the exchange-published normal-market window or ordered windows using `opensAt` and `closesAt` in Asia/Kolkata (`HH:MM`), backed by the calendar's source reference. Separate windows preserve an intraday trading halt without recording it as missing data or creating a new trading date for fees. For example, NSE/CMTR/54023 sets 24 October 2022 to 18:15–19:15 IST instead of the daytime session. A minute-start candle belongs to `[open, close)`: the 19:14 bar is the last, and a missing bar is a data gap, not a closure. A calendar determines when fills are possible; a strategy determines whether to participate. Auctions are not executable in this replay model. [Research and exchange circulars](research/nse-special-sessions.md)

Calendar corrections create new snapshot revisions. An existing archive can be republished without a candle re-upload using a calendar covering its entire date range. Publication refuses any out-of-window archive candle unless its exact timestamp and reason are supplied; the archive and exclusion audit remain available. All symbols in a pooled backtest use matching windows.

1. Verify the [backtest adoption fixtures](#nautilustrader-adoption-test) headlessly through the native strategy submission path. Use the labeled synthetic fixture with 362 of 375 candles for gap cases.
2. Connect candle storage to the standalone batch backtest API. Verify deterministic results from pinned inputs and preservation of existing candle revision IDs.
3. Complete the private backtest workspace with strategy setup selection, snapshot import and coverage, setup, saved results, comparison and direct local access. Test access control, overlapping imports, failed writes, and saved-run reproducibility.
4. Select the live feed in parallel with backtest development. Add live candle streaming and paper workflows once the feed and recovery contracts are ready. Test run state and cash reservations through order rejections, partial fills, reconnects, and failed writes.
5. Verify the [local workspace and remote live runner](adr/0011-local-workspace-remote-live-runner.md) independently. Test a fresh local database, import, backtest and restore without the runner. Rehearse remote execution and recovery with the computer off and real submissions disabled.

## Strategy library rollout

Strategies and Backtest setup render configuration from the backend's [version-specific strategy definitions](adr/0007-backend-owned-strategy-definitions.md). Resolve the latest verified runnable version only for fresh configurations. Pass the concrete version and validated parameters to Backtest setup or Deployment review. Neither path requires a saved setup ID. Existing parameter-only presets already match the setup model. Preserve their names, versions and values without migrating stock lists or rewriting runs.

Resolve stocks in the run draft, not the saved setup. Combine selected baskets and individual stocks in selection order, retaining the first occurrence of each instrument ID per strategy. Pin the resulting ordered IDs at launch. Never deduplicate across strategies. Keep each source’s type, ID and copied membership in the draft so explicit refresh or removal of one source preserves stocks still selected elsewhere. A missing source does not erase its copied membership.

1. Route the existing compiled SMA strategy through the generic library, Backtest setup, and a saved result. Verify that the same setup can use different stock pools without changing its version or parameters and that later edits cannot change an existing draft or run. When candle import moves into setup, verify that importing preserves the draft.
2. Run a second compiled strategy with different parameter fields, such as Bollinger mean reversion, through the same API and frontend without adding strategy-specific form code. This is the acceptance check for the generic path. The rotation and pairs examples in the prototype are not runnable strategies in this rollout.

### Standalone Backtests

The standalone Backtest API now serves SMA, Opening Range Breakout, and Turn of the Month. Use the input and execution needs of additional strategies to extend the launch contract rather than assuming every strategy needs the same inputs as SMA.

Implement Backtests behind their own command and result APIs. Run simulations in batches on the server and measure start-to-result time using representative workloads with a known strategy, symbol pool, date range, and candle count.

The first slice registers SMA as the validation adapter. The command pins a strategy/version, effective parameters, ordered stock pool with immutable candle revisions, cash and cost inputs, and the deployed binary checksum. A version-specific adapter validates and loads observations and returns a batch result; the worker owns queueing and atomic publication of the result and event stream. The optional named observations object is adapter-validated; SMA rejects it because this version only needs candles. A future event-driven strategy can require separate immutable input revisions rather than pretending those inputs are candle fields.

SMA reuses the verified native next-open market path without restoring Replay endpoints or cursors. This version uses one share per entry and adverse fixed slippage. Setup supports no charges, a fixed charge per fill, or a versioned Zerodha or Groww NSE cash-equity tariff. Fixed-charge and charge-free runs compare against whole shares with equal starting cash per symbol. Tariff runs settle and itemize strategy charges, but omit the benchmark and win rates until multi-share tariff calculations and final trade attribution are supported. A revision with a declared calendar uses the declared sessions; older archives without one disclose observed-session-only coverage. Runs interrupted by a restart are marked failed, with a same-build rerun available. Verified historical tariff schedules, durable build retention across upgrades, broader pre-range warm-up support, and execution adapters for the remaining research strategies are still open.

In a local debug build with disposable TimescaleDB, a cold SMA run with 2/7 lookbacks, one synthetic symbol, 261 sessions (97,875 one-minute candles), ₹100,000 starting cash, and zero costs took 10.85 seconds from submission to the saved result. It persisted 127,622 events. This is a measured fixture, not a production latency target.

### Generated strategy authoring

Handwritten and AI-generated strategies use the same Rust strategy contract and deployed catalog. Natural language is an authoring input, not an executable rule format.

Keep a version-controlled Markdown authoring guide under the backend. It explains the NautilusTrader strategy contract, Rust source placement, versioned inputs and parameters, compiled build registration, and required backtest fixtures. The generator uses this guide for authoring; the typed strategy definitions and verified builds remain the source of truth for runtime availability. Editing Markdown does not register a strategy.

Use the [repository build and deployment path](adr/0008-build-generated-strategies-outside-the-app.md) for generated strategies. The Strategies UI shows a generated card without a second approval step; this does not make the strategy runnable before verification and deployment.

First add Generate to the reference design and write the backend authoring guide. The reference design uses mock data to demonstrate a recommendation, immediate library addition, build status, and a retryable failure. Connect real generation only after two compiled strategies have been registered and exercised through the generic Strategies and Backtest setup path.

## Tools and ownership

| Purpose | Proposed technology | Product responsibility |
|---|---|---|
| Historical import | Python 3.12, uv, yfinance | Fetch completed historical candles locally and export the existing candle snapshot JSON format. Upload the snapshot to the dashboard for Rust validation, revision storage and gap reporting. Saved runs read their stored revisions. [yfinance download API](https://ranaroussi.github.io/yfinance/reference/api/yfinance.download.html) |
| Remote runner storage | Embedded SQLite on persistent disk | Persist deployment configuration, input verification metadata, command IDs, decisions, orders, fills, reservations, positions and recovery progress, not a market data archive. Keep live and remote paper records scoped to their accounts. Commit each fill and its accounting changes together. Verify restart and off-host restore without duplicate submissions. |
| Local storage | PostgreSQL with TimescaleDB via SQLx | The local database stores workspace records, backtests and synchronized copies of live results. The runner owns durable live state. Store immutable historical candles and correctable live candles in separate tables with a shared candle-series catalog. Preserve existing candle revision IDs when bringing saved data forward. The storage module owns SQL, migrations and transactions. Store cash as integer paise and prices as scaled integers with explicit precision. [Database ADR](adr/0004-local-timescaledb.md) |
| Internal interfaces | Rust domain records and candle snapshot JSON | The application calls storage operations such as reading a candle range or committing a backtest result. Strategies and the simulator receive candle records and return events. Database paths, connections and rows stay inside storage. |
| Strategies and indicators | Cargo-built native Rust strategies | Each strategy owns its indicator instances and warm-up logic. Use native NautilusTrader indicators across backtests, Paper and Live wherever available. The runner shares candles, not calculated indicators. Strategies submit native orders through the checked execution path. Store each evaluation's inputs and decision even when no order follows. Charts read the recorded indicator values. [Strategy authoring decision](adr/0003-rust-strategies-for-replay.md) |
| Simulated execution | NautilusTrader Rust `BacktestEngine`, using the pinned backend crates | Advance simulated time, submit accepted intents, and translate execution events into run records. Label generated liquidity as simulated. Verify the installed version's bar matching against the product rules. [NautilusTrader backtesting documentation](https://nautilustrader.io/docs/latest/concepts/backtesting/) |
| Allocation, charges and analytics | NautilusTrader portfolio, risk and analysis modules | Use native calculations and fee models first. Add only missing product-specific rules through supported extension points. Apply each simulator fill once. Keep these rules directly testable without the web app. |
| Application API | Axum, Tokio and Serde | Serve the built dashboard and same-origin HTTP/JSON queries and commands. For streaming workflows, send only committed progress. On reconnect, the dashboard reloads committed run state. |
| Dashboard | Svelte, TypeScript, Vite and TradingView Lightweight Charts | Use Svelte state, browser `fetch` and `EventSource`, and plain CSS. Load charts only where needed. Use the approved design for navigation and event inspection. |
| Access | Single-user loopback workspace | No workspace login. Restrict accepted Host values to the configured local address, enforce same-origin browser access and protect mutations against CSRF. Validate broker callbacks separately. Loopback alone does not identify the OS user. |
| Local deployment | Docker Compose with one app and one self-hosted PostgreSQL database with TimescaleDB Community Edition | Use Compose for everyday local operation. Publish the app at `127.0.0.1:8080`. Keep the database on the private Compose network with a persistent volume. Local startup must not depend on SSH or the remote runner. Build the static UI and Rust executables into the image. Connect through `DATABASE_URL`. This image is not required on the remote server. |
| Development and verification | Python 3.12 with uv and pytest, Rust with Cargo and cargo test | Test calculations against hand-calculated fixtures. Exercise import, backtest, close and reopen using a disposable PostgreSQL database. |

## Module layout and adapter contracts

Define small interfaces around what the workflows need. Construct the concrete adapters in the Axum and worker entry points and pass them to the modules that use them. Provider and engine settings belong at startup. A replacement adapter should need changes only to its own implementation and startup wiring when it satisfies the same contract. Use NautilusTrader's separate market data and execution clients and its node-level lifecycle where they fit. [NautilusTrader architecture](https://nautilustrader.io/docs/latest/concepts/architecture/) · [NautilusTrader adapters](https://nautilustrader.io/docs/latest/concepts/adapters/)

| Seam | Interface and ownership |
|---|---|
| Market data | Historical readers supply ordered candles from pinned snapshot revisions. Live feed adapters supply normalized quotes, trades, candles, and feed status. Each feed adapter owns its credentials, subscriptions, provider IDs, and reconnect protocol. Describe which gaps and corrections it can detect and recover. A recorded feed can exercise the same live interface. |
| Trading runtime | The worker uses an interface for advancing market time, submitting checked order intents, and receiving execution events. Use native NautilusTrader registration, routing and execution clients, not a parallel strategy protocol. Trend Buddy retains allocation, cash reservation, and run attribution rules. Native strategies use the Nautilus strategy API, so replacing the engine can require adapting those strategy artifacts. |
| Persistence | Expose operations such as reading a snapshot candle range, publishing a revision, and committing a backtest result with its events and balances. The local PostgreSQL and remote SQLite adapters each own their migrations, transactions and row mapping. Workflow modules use Trend Buddy records. |
| HTTP and progress | Axum translates HTTP requests into workflow queries and commands. It reads committed progress and delivers it over SSE. Workers own run state transitions and recovery. Reports consume committed records through the same storage interfaces. |

Specify ordering, errors, retry behavior, and recovery guarantees at each seam. Run the same workflow fixtures through interchangeable adapters and check that backtest inputs, decisions, and results remain attributable to the provider and runtime used. Introduce a Rust trait when a second implementation or a test fixture needs the same interface. Within a process, use typed calls and the Nautilus node's existing routing where applicable.

## NautilusTrader integration

Use NautilusTrader as the target runtime for historical backtesting, local and remote Paper, and remote Live. Reuse Rust strategy logic and indicators across modes. Share runtime infrastructure on each host, not account state. Use NautilusTrader for routing, order lifecycle, engine risk checks and simulated matching. Only the broker confirms live fills. Trend Buddy owns the application API, saved runs, and the policies and records shown to the trader. [NautilusTrader architecture](https://nautilustrader.io/docs/latest/concepts/architecture/) · [Rust capabilities](https://nautilustrader.io/docs/latest/concepts/rust/)

| Area | Proposed integration |
|---|---|
| Historical backtesting | Read pinned PostgreSQL snapshot revisions into `BacktestEngine`. Consider `BacktestNode` and its Parquet catalog if measured workloads need a separate batch research path. [Rust backtesting](https://nautilustrader.io/docs/latest/how_to/run_rust_backtest/) |
| Paper operation and live charts | Validate a runner-hosted Rust `LiveNode` and `SandboxExecutionClient` for simulated orders, isolated from live execution. Feed charts from temporary live state under the [market-data design](#market-data-fetching), not a permanent live candle archive. Adapter availability and recovery need validation. [Integration directory](https://nautilustrader.io/docs/latest/integrations/) · [Sandbox execution](https://nautilustrader.io/docs/rust-api-latest/nautilus_sandbox/execution/struct.SandboxExecutionClient.html) |
| Live execution | Route checked intents through the remote runner’s NautilusTrader execution path and Zerodha adapter. Map broker acknowledgements, rejections and fills to the originating deployment. Never use simulated matching as a fallback. Verify partial fills, reconnects and uncertain submission against a mock broker before enabling real orders. |
| Risk and accounting | Use Nautilus for engine-level validation and order and fill events. Route strategy order submissions through Trend Buddy's allocation, blocked cash, and run position checks before matching. Verify that native strategies cannot bypass those checks on supported submission paths. Use Nautilus portfolio values to reconcile Trend Buddy's charge, settlement, and attribution calculations. [Execution and risk](https://nautilustrader.io/docs/latest/concepts/execution/) |
| Persistence and recovery | Keep local PostgreSQL authoritative for historical inputs and backtest results. Recover live decisions, reservations and order history from the runner’s durable records and reconcile with the broker. Evaluate the Nautilus event store for engine diagnostics and restoration of engine-owned state. Its documented capture is asynchronous and streamed market data stays in the data catalog. Verify crash recovery with open orders, partial fills, and feed gaps before relying on it. [Event sourcing](https://nautilustrader.io/docs/latest/concepts/event_sourcing/) |

The [backend audit](research/nautilus-backend-audit.md) measured Rust crates `0.69.0`. The migration targets [NautilusTrader v2.0.0rc12](https://github.com/nautechsystems/nautilus_trader/releases/tag/v2.0.0rc12): [Rust crates 0.71.0, minimum Rust 1.100.1](https://raw.githubusercontent.com/nautechsystems/nautilus_trader/v2.0.0rc12/Cargo.toml). Recheck all five baseline differences on this release before retaining a workaround. Run the [backtest adoption fixtures](#nautilustrader-adoption-test) on the chosen version, especially next-open market fills, touch-only limit bars, and missing minutes. Nautilus can process commands after strategy callbacks at the same market-data timestamp, so verify the boundary using the application's public order submission path. Verify paper fills and recovery with a recorded feed before adopting the sandbox for paper operation. [Backtest execution flow](https://nautilustrader.io/docs/latest/concepts/backtesting/execution-flow/)

## Backtest and persistence contract

A joint backtest uses one simulation clock and one account. Pin each strategy’s build, parameters, inputs and allocation. Attribute orders, fills and charges to the originating run and publish one result. Verify that starting cash is counted once and that strategy net P&L sums to account net P&L.

Backtest size depends on the strategy and the trader's selected stock pool, interval and date range. Describe each benchmark with those settings, the strategy version and its warm-up history. The example strategy's benchmark does not set a product limit.

- The strategy chooses the order type and quantity, sets the price on a limit order, and decides how to handle fills or rejections. Trend Buddy passes those instructions to NautilusTrader unchanged after the required allocation, cash and share-ownership checks. The simulator executes market and limit orders under the run's recorded fill assumptions.
- Strategy authors call Trend Buddy once per decision to record the outcome, the reason and the input values their rule used. This includes a hold. If missing data prevents evaluation, the simulator records the missing input and the skipped evaluation.
- Treat a one-minute candle as the interval starting at its timestamp. Build expected intervals from a versioned NSE session calendar in Asia/Kolkata. At a shared boundary, finish the preceding candles for all stocks, evaluate strategies in a recorded order, then process the next opening prices. This lets a pool-wide rule see all completed inputs and prevents it from seeing the next open while sizing an order.
- Give each backtest one writer. Check account cash and strategy buying power together before reserving a buy. Deduplicate retried writes by run and sequence. Use the pinned inputs for deterministic recovery.
- Record the exact compiled build, snapshot revisions and warm-up bounds, simulator version, adjustment policy, calendar, strategy order, settings, charge schedule, and fill assumptions. Corrected candles create a new revision. Repeated imports of identical candles reuse the existing revision.
- For the new [time-series workflow](#market-data-fetching), fetch missing historical candles on demand and pin backtest inputs automatically. Do not require the trader to capture the live chart as a snapshot.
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

Require these fixtures to pass before accepting backtest results. If a fixture requires replacing NautilusTrader's matching loop, save the failing trace and report the gap rather than implementing another matching loop.

## Decisions before financial results can be accepted

Resolve the selected backtest profile before queueing. Check support for every participating strategy. Pin the profile name, applicable tariff version or custom fee values, and effective slippage with the result. Verify that changing the remembered profile affects fresh drafts but not reruns or paper tariff selection.

A built-in broker profile applies a published tariff to the selected dates as a pricing scenario. Validate fees against the reference broker and distinguish historical cost assumptions from live account charges. [Broker cost research](research/broker-trading-costs.md)

Broker tariff results show itemized fill charges and net performance. A costed buy-and-hold benchmark requires applying the tariff to multi-share orders. Win rates require final trade-level attribution of daily charge adjustments, including adjustments posted after an earlier trade closed.

Version the charge schedule and daily rounding. For Live, also version the NSE settlement calendar. Pin the selected named simulation cost profile for a costed date without a verified tariff. Allocate shared account-day charges by applicable fill value and reconcile rounding against the single account charge. For Live, track broker buying credit separately from settled cash and reconcile eligible proceeds without double counting. Reserve a market buy using the signal close, slippage, and estimated charges. Recheck the full cost at the actual open before matching and reject the order if funding is insufficient. Candle import accepts declared regular and special normal-market sessions with raw or unknown adjustment. Corporate actions and auction execution remain separate concerns.

## Live trading design

Design market-data fetching first, then order placement and storage for paper and broker execution. This is a design sequence, not a change to the existing read-only broker integration. Market-data source selection remains independent of the execution destination.

### Market-data fetching

- Store and query historical candles, including volume, by instrument and market time. For each new backtest, verify coverage against the exchange trading calendar for every admitted symbol and required interval. On Start, use stored candles only if they match the required interval and adjustment policy; fetch missing candles, then validate again. Show progress while fetching instead of rejecting the initial cache miss. Accept a provider only if it covers the full required range, including any separately declared mandatory historical inputs. If the primary provider cannot supply that coverage and fallback is enabled, discard its incomplete result for the launch and request the entire required range from yfinance. Do not splice providers within an instrument and interval. If no provider qualifies, show the affected symbol, interval, and missing ranges without starting. Fetch optional indicator warm-up from the selected source and pin what is available; a shortfall does not trigger fallback or block launch. Validate the exact pinned inputs the worker will read. Existing backtests keep their original snapshot references. [Time-series decision](adr/0009-market-data-by-instrument-and-time.md)
- Support independently enabled provider adapters with separate workspace selections for live data, historical data, and the execution broker. A broker-backed data adapter is eligible only for the purposes and inputs it supports. Resolve the live source automatically for each selected instrument; existing deployments retain their pinned sources. Do not expose a per-chart picker or silently switch a running deployment. If no eligible live paper source is connected, report a workspace setup blocker and link to Settings; report per-symbol blockers only after checking the connected provider. Each adapter owns credentials, provider instrument identifiers, subscriptions, and reconnect behavior. Use server-side WebSockets for live observations and REST for historical warm-up and candle backfill. Keep provider identity on observations. Closing the browser does not stop the server's feed.
- Use NautilusTrader subscription routing per host. Native data clients own provider connections. Share a subscription only for the same provider connection, instrument and compatible data requirements, and only when the feed permits each intended use. Never pass provider credentials to strategies. Restore active subscriptions on reconnect and unsubscribe only when the last consumer leaves.
- Verify that five deployments requesting the same eligible RELIANCE stream create one upstream subscription and each receives the same ordered updates. Stopping one must not interrupt the other four. A deployment requiring a different source must not receive that stream.
- Use NautilusTrader bar aggregation centrally on each host. Strategies declare their required timeframes. For each eligible source stream, instrument, session window and timeframe, build one in-memory candle series and distribute completed candles to subscribers. Respect exchange session breaks and flag incomplete intervals rather than treating missing data as a complete candle. Keep raw quote evidence separate for order matching.
- Verify that three strategies requesting five-minute candles share one aggregation and receive identical completed bars. A concurrent one-minute request uses the same eligible feed but closes independently. Removing the last five-minute consumer must not interrupt the one-minute series.
- Verify that the same build, parameters and ordered candles produce identical indicator values and readiness across modes. With two lookbacks on the same stream, restarting one strategy must not reset the other’s indicators.
- Start with a Zerodha adapter for live charts and ingestion testing, using [Kite Connect's Rust client](https://github.com/zerodha/kiteconnect-rs) behind the shared interface. Keep using the synthetic feed for paper execution tests until an eligible live paper source is available. Kite is not a paper feed. Upstox is optional and requires account credentials for both live streaming and historical candles. [Provider research](research/paper-market-data.md)
- Keep chart data temporary. Remote Paper and Live fetch warm-up and recovery history directly from the pinned provider on demand. Keep candles and ticks in memory, not in SQLite. Persist source, instrument, interval, sequence ranges and digests of ordered input batches to verify fetched history. If history is unavailable, changed or too coarse to reconstruct the original inputs, pause and show the gap. Never substitute candles for ticks or silently switch providers. Each strategy records the metrics it needs to explain the decision in its event log. Order prices and fills belong to the order book. This does not limit historical candle storage for backtesting.
- Pause strategy submissions for affected deployments when a required input is stale or missing. Keep processing broker updates and allow cancellation. Paper matching for an affected instrument stops while quotes are stale; keep its reservations until cancellation or a verified fill. On reconnect, require fresh per-symbol data and recover required candle history for charts and indicators. Chart recovery is automatic; affected deployments stay paused until warm-up and reconciliation are complete and the trader reviews the gap and explicitly resumes. Backfill does not trigger orders for past signals and does not establish fills.

### Order placement and storage

Choose the execution destination when starting a deployment: Local Paper, Remote Paper or one specific broker account. Keep it fixed for the run's lifetime. Starting real-money execution requires a separate deployment; changing the displayed environment is not an order action.

Start from the compiled strategy selection in Strategies. Deployment review shows blockers; on confirmation the server checks the exact build, effective parameters, resolved instruments, destination, applicable product eligibility, feed readiness, and account limits again. A prior backtest or paper run is not a launch prerequisite. Pin the compiled artifact identity, effective settings, instruments, their data-source identities, and execution destination to the run. Never substitute a new artifact or source on upgrade or restart. Existing exposure remains with its original deployment. A new paper deployment may be confirmed when the exchange calendar says the market is closed if the feed connection and symbol coverage are verified. Persist it as **Waiting for market open**; automatically start evaluating only after the session opens, required warm-up is complete, and fresh inputs arrive. Waiting for a scheduled session is distinct from an interruption of a running deployment.

Discover deployment candidates from the same compiled strategy versions as backtesting, without a second strategy or symbol allowlist. The worker must evaluate the selected strategy on the resolved stock pool. Synthetic fixtures exercise this path; the fixture's symbols and strategies do not define production eligibility. Verify this with SMA crossover on BEL when its required inputs are available, and with a newly discovered version that needs no edits to deployment code.

Move scheduled-close and historical batch strategies to a common point-in-time evaluation contract. Backtest replays inputs through it; paper and live feed it as inputs arrive. Given the same build, parameters, initial state, and ordered sequence of inputs and execution updates, all three modes produce the same strategy decisions and order intents. Simulation and broker execution remain separate. Strategy decisions must not depend on a backtest end date or other information unavailable at decision time.

Declare required inputs with the compiled strategy version, including non-price observations such as announcements and eligibility. At deployment review, automatically resolve the workspace’s assigned eligible source for each selected instrument and every required input, and check the verified history needed for warm-up. The trader does not choose a quote source per deployment. Show the resolved sources before confirmation and pin them to the run. Name the missing or stale input and affected scope when blocking a deployment; never substitute another instrument or use a historical candle as an executable quote. A historical observations file is not a current feed, and warm-up does not submit orders.

Deliver corrections to the strategy as new observations at the time they become available. Preserve the original decision and the evidence it used. Each strategy defines how to respond to a correction; the runtime does not automatically cancel, replace, or submit an order on receipt of one.

An app upgrade may remove an older strategy build. If a pinned build is unavailable after an upgrade or restore, pause that deployment's strategy evaluation and show why. Preserve its run history, order ownership, and positions. Reconciliation and otherwise available cancel and close controls must work without the strategy artifact.

Run live strategies only on the remote runner. Use the same paper engine locally (default) or remotely (explicit). Pin the execution host at launch. Verify remote paper fills with the workspace offline and broker submission disabled. Verify local paper works without a remote connection. Paper and live use the same strategy evaluation and checked order-intent path. Route checked intents to the destination's execution adapter: the NautilusTrader sandbox produces simulated fills from eligible quote evidence, and the Zerodha adapter records fills reported by the broker. The first broker release covers the full NSE cash-equity product/type matrix below rather than a one-strategy or one-instrument pilot.

Use the [Kite order and trade APIs](https://kite.trade/docs/connect/v3/orders/) as a field reference, not as the app's schema. Keep the strategy event log separate from the durable order book and link a strategy-generated order to the decision that requested it.

| Record | What it owns |
| --- | --- |
| Strategy event | Run, instrument, decision time and outcome, reason, and the strategy's selected metrics. No separate live candle copy is required. |
| Order | Trend Buddy order ID and origin (manual or strategy); run required only for strategy orders; destination and account; instrument and side; order type, broker product and validity as applicable; requested quantity and applicable limit or trigger price; filled, open and cancelled quantities; average fill price; current status and rejection reason; lifecycle timestamps and broker and exchange IDs where available. |
| Fill | One execution's quantity, price and timestamp, linked to its order. For paper, attach the bid or offer, displayed size and timestamp used to match it. For broker execution, record the broker-reported fill and trade ID, not an inference from market data. |

Persist order history in Trend Buddy. Kite's order book is day-scoped, and a placement response with an order ID is an acknowledgement, not a fill. Only orders attributable to Trend Buddy are included in its order book.

Use linked durable records for orders, meaningful status changes, and individual fills. Paper and broker executions share the storage model, not account state. Deduplicate fills by execution identity within the destination and update the order, position, and reservation in one transaction. If an order partly fills and the remainder is cancelled, keep the filled position and release only the remaining reservation. Preserve existing paper order history through migration.

#### Order products and execution types

The strategy requests a product and execution type separately. The supported design covers **Longterm** (`CNC`), **Intraday** (`MIS`), and **MTF**, and **Market** (`MARKET`), **Limit** (`LIMIT`), **Stop-loss limit** (`SL`), and **Stop-loss market** (`SL-M`). Market orders have no limit or trigger, limit orders carry a limit price, stop-loss limit orders carry both prices, and stop-loss market orders carry a trigger without a limit price. The adapter applies broker-required protections and validates account, instrument, side, and order-type eligibility. Never fall back to another product or execution type without a new strategy request.

When implementing, add parameterized unit tests for every cell of the 3 × 4 product/type matrix. Verify the broker parameters for eligible combinations and explicit rejection for ineligible ones, including buy/sell cases where rules differ. Also test missing or invalid prices and triggers, tick-size handling, market protection, disabled products, and that failed validation sends no broker request. [Kite order parameters](https://kite.trade/docs/connect/v3/orders/#regular-order-parameters) · [MTF eligibility](https://support.zerodha.com/category/trading-and-markets/margins/margin-trading-facility/articles/buy-stocks-using-mtf)

Paper uses the same execution types, but initially supports only Longterm. Reject Intraday and MTF in paper until the simulator models their margin, charges, and square-off behavior. Do not impersonate either product with cash-only fills.

#### Authorization and uncertain placement

Check manual sells against confirmed non-strategy holdings less pending sell reservations. Reserve the quantity atomically and block sales when ownership is unresolved.

A manual order requires the trader’s confirmation of that order, not a deployment. Route confirmed manual orders through the same destination-specific account checks, order storage and reconciliation as deployment orders. Use the paper matcher for Paper and the broker adapter only for Live. A manual order has no strategy run or deployment allocation. The assistant cannot submit orders or grant trading authority.

Starting a broker deployment explicitly confirms its account, allowed symbols, capital limit, and maximum order value. Its strategy can submit automatically within those bounds. A broker connection does not grant this authorization. Persist a rejected request and reason when a bound is exceeded; do not send it to the broker.

Apply maximum order value and deployment exposure limits to full notional value, including outstanding exposure-increasing orders. Check available funds and broker-required margin separately. A low margin requirement does not raise the deployment's exposure limit. Before submitting an exposure-increasing order, atomically check and reserve against the deployment's limit and the available funds or margin of the shared broker account, accounting for outstanding reservations without subtracting amounts already reflected by the broker twice. Claim ownership of the account, instrument, and product in the same transaction so concurrent deployments cannot both claim the position.

Persist the order request, any reservation, and its unique correlation tag before making the broker call. If acceptance is uncertain, keep the reservation and block new submissions for the affected broker account, instrument, and product. Reconcile against the same account using exact broker identifiers or the saved tag. The tag is for correlation, not idempotency. Do not automatically submit again. If the outcome remains unresolved, surface it for review. Unrelated positions may continue only if their inputs and broker account state are sound.

Use [Kite WebSocket order updates](https://kite.trade/docs/connect/v3/websocket/#postbacks-and-non-binary-updates) for timely status changes and REST to recover missed updates and retrieve individual trades. After disconnect, session expiry, or restart, block new broker orders until the same account reconnects, outstanding orders, fills, and positions have been reconciled, and the trader explicitly resumes. Keep unresolved deployments paused. An absent order in the current day's broker book is not evidence of cancellation.

Pause prevents new strategy orders but does not cancel working orders or stop fill processing. Cancellation is a separate action. Pause also does not disable the scheduled Intraday exit for deployment-owned positions.

#### Intraday exits and position changes

Block new Intraday exposure at the configured entry cutoff and cancel outstanding entry orders before exiting the confirmed remaining deployment-owned quantity ahead of the applicable [Zerodha square-off window](https://support.zerodha.com/category/trading-and-markets/trading-faqs/market-sessions/articles/intraday-auto-square-off-timings). Reconcile fills that race with cancellation and any unresolved exit before sending a replacement. Confirm the exit from fills; neither submitting a square-off order nor the market closing proves the position is flat. Show incomplete exits in **Needs attention** with the remaining quantity and reason. If Trend Buddy cannot submit, direct the trader to manage the position at the broker. Reconcile external or broker-initiated changes without listing their orders as strategy-generated orders.

In the first broker release, only one deployment can own a position for a given broker account, instrument, and product. Retained positions and unresolved orders keep that ownership with the original deployment. Flag pre-existing or externally changed positions for reconciliation; never infer ownership or sell those shares on behalf of another deployment.

Closing a deployment is distinct from pausing it. Both close choices stop new strategy orders, cancel working orders, and reconcile cancellations and any fills that raced with them:

- **Keep positions** retains deployment-owned Longterm or MTF positions. Show that any working protective orders will be cancelled. Do not offer this choice while an Intraday position remains open.
- **Square off** closes only the deployment's confirmed remaining quantities. Keep the close in progress until fills confirm the position is flat; show incomplete exits and unresolved orders rather than marking the deployment closed.

### Delivery and verification sequence

1. **Market data.** Deliver symbol/time storage, backtest preflight and automatic historical backfill, and the Kite chart feed. Verify that complete local data starts a backtest without a fetch, partial coverage fetches only missing ranges, unresolved gaps block the original request, only an explicitly confirmed and valid reduced pool can start, old results retain their inputs, and a chart reconnect does not submit retrospective signals.
2. **Paper execution.** Connect the compiled strategy selection to paper deployment review and verify the durable order book and Longterm execution against synthetic feeds. Label synthetic runs as such. Exercise all four execution types, partial fills, cancellation, duplicate delivery, restart, and the difference between pausing and closing. Preserve existing paper history. Enable live paper only after confirming that the provider permits server-side paper execution on NSE data and retention of the evidence the simulator needs. Evaluate Upstox first; do not use Kite for paper matching.
3. **Broker execution.** Verify the Zerodha adapter with mocked responses. Cover all 12 product/type combinations, applicable restrictions, exposure and funds limits, lost acknowledgements, partial fills, duplicate updates, reconnect, position ownership, and close behavior. Keep real submissions disabled until a broker account is configured and the trader confirms the specific manual order or explicitly authorizes the relevant deployment.
4. **Production rehearsal.** Keep real submissions disabled on the remote runner. Exercise strategy selection, Deployment review, the remote runner, and the order book. Verify the run continues after the personal computer shuts down. Rehearse an uncertain acceptance, a restart with a partially filled order, and an off-host backup restore. Verify reconciliation preserves positions and reservations without replaying a broker submission. After verification, enabling real submissions and confirming a specific live deployment are separate actions.

## Paper operation

Record each paper deposit once with its account, timestamp, amount and request ID. For **Add funds and allocate**, commit the deposit and linked strategy limit increase together. A retry must not credit either twice. Reallocating existing cash creates no deposit. Exclude deposits from trading P&L and adjust returns for cash flows. Check manual buys against unallocated funds in the same transaction that reserves cash for the order.

Select a feed that satisfies the [paper operation requirements](SPEC.md#paper-operation). Database health and feed readiness are separate signals.

Scope paper commands, event IDs and cached records by account. Test identical strategy and run IDs on both hosts: a local deposit, fill or pause must not change remote state, including after reconnect.

Manual orders and all runs in the paper account share the remaining executable size on each side of an instrument's observed quote. Process competing eligible orders in a deterministic order, using their persisted arrival sequence to break ties, and debit each fill before the next match. A duplicate delivery of the same observation must not replenish its size. For example, if two market buys of eight shares reach the same ten-share offer, the first fills eight and the second fills two and cancels six. Use NautilusTrader to match against the remaining size; do not use its L1 residual-price rule to simulate unavailable size. [NautilusTrader liquidity consumption](https://nautilustrader.io/docs/latest/concepts/backtesting/fill-prices-and-matching/#order-book-immutability)

On restart, restore working orders, reservations and committed fills without matching against a pre-restart quote. Only verified recovered execution evidence can establish a gap fill; a fresh quote can support a new fill after review and resume. Candles used for chart recovery or warm-up do not establish fills.

Require an explicit Zerodha, Groww, or None choice for the first deployment. Under the shared account lock, reject conflicting tariff versions and pin the account choice to every run. Reconcile account-day charges across all contributing fills in the same transaction. Preserve fee-free legacy history and include estimated charges in reservations and actual charges in net P&L. Credit each Paper sale immediately at fill value less charges. Apply only the difference on reclassification. Do not create a pending settlement or broker credit for that sale.

Zerodha is the first broker connection. Market data provider selection remains independent; connecting Zerodha does not select a paper feed. Scope broker order reads to persisted orders that Trend Buddy submitted, identified by broker connection and broker order ID. Never infer order ownership from symbol, side, quantity, or time alone. Broker holdings are a separate read and may include positions from outside Trend Buddy.

### Zerodha connection and holdings

Present one Zerodha connection and one Zerodha choice in each applicable Settings picker. Live data, historical data, and the execution broker are still independent choices. An existing Zerodha or Zerodha Kite Connect selection carries over without changing saved runs or holdings history. The same connection will serve live execution once the order lifecycle is verified against a mock broker. A saved connection or provider selection does not authorize real orders.

Set both `ZERODHA_API_KEY` and `ZERODHA_API_SECRET` on the backend and register the origin followed by `/api/broker/zerodha/callback` as the Kite Connect redirect URL. Leave both unset to disable the integration. Do not log callback query strings; they carry a short-lived Kite request token. Store the access token in private backend storage, outside the portfolio database. At startup, verify it with Zerodha before restoring the connection. Remove a rejected token. If verification fails temporarily, show disconnected but retain the token for the next startup check.

Submit orders from the remote runner’s [registered static outbound IP](https://support.zerodha.com/category/trading-and-markets/general-kite/kite-api/articles/static-ip). Opening the local workspace does not sign the trader into Zerodha. Do not automate broker login; the [Kite session token](https://kite.trade/docs/connect/v3/user/#token-response) expires the next morning and may be revoked sooner.

The private API exposes `GET /api/broker/zerodha` for connection status, `POST /api/broker/zerodha/connect` to return the Kite login URL, and `DELETE /api/broker/zerodha` to revoke the session. Navigate to the returned URL from the local workspace.

The Zerodha holdings endpoints persist the latest complete demat holdings fetch per Zerodha account and India calendar date. Older snapshots from either Zerodha option remain available using Zerodha's account ID. On page open the response returns the latest holdings, source, fetch time (not a valuation timestamp), cached flag, account ID when available, and earlier saved dates in `savedDates`. It does not send the older holdings. An empty successful fetch is valid. A failed or equity-only refresh does not overwrite a complete snapshot or change its sync time. A refresh failure for a known account reads only that account; when disconnected, read the most recently synced Zerodha account. Do not persist broker tokens with holdings.

The private `GET /api/broker/portfolio/snapshots/{date}?accountId=...` reads the saved holdings and original fetch time for the account and India date supplied by the initial response. Selecting an older date does not contact Zerodha or resolve the latest connected account again.

Instrument identity and classification live in PostgreSQL. A listing stores exchange, symbol, and the verified ISIN when known; classifications are shared by ISIN across listings. Market-data registration and persisted broker holdings queue newly discovered listings. The migration also queues existing symbols and saved holdings. A background worker resolves identifiers from the Upstox instrument reference, identifies verified funds using Kite and exchange metadata, fetches market-cap bands from AMFI, and looks up sectors for NSE securities. Unavailable data stays unclassified and is retried without blocking holdings or market-data operations.

The local `GET /api/broker/portfolio/classifications` returns current classifications and listing-to-ISIN mappings. Dashboard and Portfolio use the same current classifications for all snapshot dates. Fund constituent weights and new broker balances are not included.

## Shared contracts

### API documentation

Serve Swagger UI at `/api/docs` and its OpenAPI document at `/api/openapi.json` from Axum. Apply the same loopback and browser access rules as the workspace. Keep the document tied to the Rust routes and request and response types. Cover the application API's request bodies, errors, session requirements, and SSE response types. Interactive requests use the same origin and access rules as the app. Verify that signed-out production requests for the UI and document receive the same authorization response as other private API routes.

### Optional AI provider

Use one backend interface for the assistant, strategy generation and Insights reports. Share an OpenAI-compatible adapter across local and cloud endpoints where supported. Configure the endpoint, model and optional credential separately from market data and broker settings. Cloud analysis may use exact holdings, quantities, investment values and trading history without masking amounts. Build context from financial records, excluding broker credentials, API keys and session tokens. Keep credentials out of prompts, logs and browser responses. A local endpoint must be reachable from the backend, not just the browser.

Treat assistant proposals as draft inputs, not executable commands. Use the same validation and authorization as manual entry when the trader confirms the reviewed values. Model output cannot invoke save, launch or order submission directly. Verify that generating, reopening or dismissing an order proposal creates no order or reservation in either mode.

When disabled, make no model requests. On failure, report the affected AI feature as unavailable without switching providers or interrupting data refresh, backtests or order processing.

### Insights data and reports

Use an Insights market data source that covers a fixed set of NSE sector indices. Store observations with their source and market timestamp. Compute each rolling return in Rust using the latest usable index level and the closing level 1, 5, or 21 exchange sessions earlier. Count back from the current session when it has a usable observation and otherwise from the latest completed session with usable data. Expose the source, period, timestamps, and coverage to the UI. The existing candle snapshots and recorded paper feed are insufficient for a current sector heatmap.

Keep a server-side market data cache shared across visits. Measure its one-hour lifetime from the last successful refresh. Have the page check at cache expiry while open and check on entry or reload. Coalesce simultaneous requests for stale data into one refresh. A failed refresh leaves the last successful result available with a stale status and preserves its original timestamps. Keep the last successful fetch time distinct from the latest market observation time.

Persist the report brief and the brief revision used for each generated report. When AI is enabled, on initial usable data or a change to the data, automatically generate one report for that market data revision and the current brief. A successful refresh that returns the same observations reuses the latest report. Editing the brief saves it for the next automatic report and lets the trader explicitly request a report using the current data. Coalesce duplicate generation requests for the same market data and brief revisions. Give the generator the available observations and computed figures alongside the brief revision. Store the completed report with its input references and generation time. Keep report generation status independent of market data freshness so the page can show a fresh heatmap while a report is pending or failed.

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

Assign raw one-minute series with declared regular NSE session calendars. The stored series must cover both the scored dates and the warm-up starting at `historyFrom`. Attach a JSON file in Backtest setup, using this shape:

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
