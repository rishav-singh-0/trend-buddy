# Trend Buddy

Working specification for the rebuild · 30 November 2026

## Product intent

Trend Buddy is an open-source tool for traders who write their own strategies, want to automate their orders, and want to see how much of their portfolio depends on each sector. A trader might get an idea from a mathematics paper or write a rule that reacts to news or another event. They should be able to test a strategy on historical inputs, run it on new inputs, and trace an order and its fills back to the strategy version that produced the signal.

The product spans three distinct activities. A backtest replays historical data under explicit execution assumptions. A paper run consumes current data and simulates execution. A live run consumes current data and sends orders to a configured broker. The trader should be able to tell which activity generated every result.

## First release

The first release helps a trader decide whether to keep running a strategy they wrote. They replay historical prices and volume with simulated money. Strategies can use indicators derived from those inputs. Paper runs on incoming data, real-money execution, and strategies that use news or other external events belong to later releases. If an expected buy never happens, the trader can check whether the rule signaled a buy, whether the strategy had enough cash, and whether the order filled.

The first release is a privately accessed browser app for one trader. The trader signs in with their GitHub account. The trader adds their own strategies and can replay several together in one simulated trading account. The trader selects one or more NSE stocks for the same replay. The simulated orders follow Zerodha's cash-and-carry equity rules. It pays for purchases in full and can hold shares overnight. Zerodha applies intraday brokerage when the trader buys and sells the same shares on the same day. After each fill, the trader can see what each strategy holds and how much of its allocation remains available. Real-money execution belongs to a later release. [Zerodha product definitions](https://support.zerodha.com/category/trading-and-markets/charts-and-orders/order/articles/what-does-cnc-mis-and-nrml-mean)

The selected stocks form the replay's stock pool. A strategy can trade a fixed stock, evaluate stocks independently, or choose and change which stocks it trades during the run. Its rules determine when to select and what inputs to use. For example, a strategy can select several stocks in the morning and replace one later when its rule triggers. At each selection it can use only information available by that replay time.

Changing the selection leaves existing shares and open orders in place unless the strategy requests a sale, cancellation, or amendment. The run records each selection decision with its timestamp, previous and resulting selection, and input values, including decisions that produce no order.

The strategy defines which inputs it requires. If its rules explicitly allow a partial pool, it can evaluate the available stocks and the run logs each excluded stock and its missing input. If required inputs are missing, the run logs the skipped decision.

The first release includes an example strategy and a saved run. The trader can trace a buy from signal to fill, change an averaging period, and replay it. The example compares two moving averages on completed one-minute candles. The trader can fetch historical candles locally via yfinance and upload the candle snapshot for replay. A crossover can trigger an order only after the candle closes. For adjacent candles, a market order triggered at one candle's close uses the next candle's opening price with the run's slippage applied. The trader can inspect both candles, the fill price, and the assumption used. The demo labels generated quotes, quantities, and trade events as simulated. A one-minute candle contains aggregate prices and volume and cannot establish the spread or available quantity when the order arrived. [yfinance historical data](https://ranaroussi.github.io/yfinance/reference/api/yfinance.download.html)

Each independent replay starts with its own simulated account, the selected starting cash, and no positions or orders. Strategies deliberately replayed together share that replay's account. The trader can advance one candle at a time or run to completion. Given the same inputs and settings, both produce the same trades and statistics.

At the end of the selected range, cancel outstanding orders before squaring off the shares actually held. A signal on the final candle stays visible with the reason it could not fill. Price each forced sale at the last available candle's close adjusted for slippage. Show the candle time, label the sale as an end-of-replay square-off, and include the sale and its charges in final P&L.

If the next expected candle within a trading session is missing, a market order due at its open expires unfilled. Record the missing interval as the reason.

For a buy limit already open when a candle begins, an open below the limit uses the opening price adjusted for slippage, capped at the limit. Otherwise, a low strictly below the limit simulates a fill at the limit. A touch alone leaves the order open. Reverse the rule for sells: an open above the limit uses the opening price adjusted for slippage with the limit as a floor. Otherwise the high must exceed the limit. The run records these as simulated fills.

The first sample contains 362 one-minute candles for Infosys on 27 November 2026. The timestamps jump from 15:15 to 15:29 IST. The replay can finish with that gap. For each stock and candle interval, log the expected, observed, and missing candle counts over the selected range, using scheduled trading intervals. List the first and last missing timestamp and count for each gap. In this sample, 13 one-minute candles are missing from 15:16 through 15:28 IST inclusive. Record the time and required input for each skipped evaluation so the trader can distinguish missing candles from decisions affected. Decisions with complete inputs continue. A rule that needs five consecutive one-minute candles waits until it has five again before evaluating.

Zerodha is the reference for order behaviour and charges. Historical replay simulates market and limit orders under the recorded fill assumptions. A later paper mode will use incoming bids, offers, and trade updates. For each simulated fill, the trader can inspect the time, quantity, price, charges, and market data behind it. The simulator also shows partially filled, open, and rejected orders. [Zerodha charges](https://zerodha.com/charges/)

An open buy order blocks cash against the requesting strategy's allocation. For a limit order to buy 100 shares at ₹250, it blocks ₹25,000 plus estimated charges. If 20 shares fill at ₹250, the account pays ₹5,000 plus applicable charges. The unfilled 80 still block ₹20,000 plus estimated remaining charges. The dashboard excludes that blocked amount from cash available to trade.

For the later paper mode, the live feed must permit paper trading. Zerodha's published Kite Connect terms prohibit using its APIs or live data for mock trading apps. The choice of a feed for the simulator remains open. [Kite Connect terms, section 2(a)](https://kite.trade/terms/)

Upstox lists private paper trading by an account holder as a permitted use of its feed. NSE's data policy also restricts supplying exchange data to individuals engaged in virtual trading or simulation. Whether the Upstox permission covers this specific NSE use is an open question when choosing a provider. [Upstox API usage policy](https://upstox.com/developer/api-documentation/api-usage-policy/) · [NSE data policy, section 7.4](https://nsearchives.nseindia.com/web/sites/default/files/inline-files/NSE_Data_Sharing%26Usage_Policy.pdf#page=6)

The trader sets the trading account's starting cash, called its trading quota. Strategies can use only that account's funds and their own positions. Recording existing investments and reviewing their sector exposure belong to a later release.

Available cash is the trading account's settled cash less cash reserved for open buy orders. Settled gains increase what the account can spend and settled losses reduce it. If ₹50,000 grows to ₹55,000 in settled cash after charges and there are no reservations, the full ₹55,000 is available at the account level. Each strategy's orders must still fit its allocation.

The trader sets each strategy's starting allocation. Each strategy can reinvest its own settled profits. Trading losses, brokerage, transaction taxes, and other charges reduce that strategy's buying power. Each charge counts once. For example, A starts with ₹30,000 and B with ₹20,000. A closes a trade with ₹5,200 in gross profit and ₹200 in total charges. Once the proceeds settle, with no other positions or orders, A can use ₹35,000 and B can still use ₹20,000. An unrealized gain adds no spendable cash.

A buy, including estimated charges, must fit both the unused portion of the strategy's current limit and the account's available cash. The risk management engine checks both balances and reserves the amount in one operation before sending the order to the simulator. It rejects an unfunded request, records the reason against the requesting run, and leaves no reservation.

A manual limit change takes effect immediately. If A has ₹18,000 in positions and ₹4,000 blocked for one open buy, a cut to ₹20,000 leaves ₹2,000 for that order, including estimated charges. The engine reduces the unfilled quantity to the largest tradable quantity that fits. Once the simulator confirms the amendment, it releases the excess reservation. The amount needed for the remaining order stays blocked. If the reduced limit cannot fund even one share of the open buy, the engine immediately stops that strategy and cancels its outstanding orders. It keeps cash blocked until cancellation is confirmed. If the strategy still owns shares after any final fills, the trader chooses square-off close or soft close.

Two strategies can buy the same stock independently. If A buys 10 Infosys shares and B buys 5, the trading account shows 15. B can sell its 5. The engine rejects a sell order from B for 6 even though the account owns enough shares to cover it. Each fill stays attributed to the strategy and run that placed the order.

A new paper run starts with zero shares, no orders or trades, and zero P&L, even when it uses the same strategy version. It can buy with the strategy's remaining buying power. Starting a run adds no cash to the account. If run 1 kept 20 shares after a soft close and run 2 buys 5, the strategy holds 25 in total. Run 2 can sell at most 5. The trader can sell the other 20 from run 1.

Pausing and resuming continues the same run. After resuming, the trader sees the same start time, positions, trade history, and cumulative P&L. Only starting a new run creates a fresh record.

While paused, the strategy places no new orders. Existing orders remain eligible to fill. An open buy keeps cash reserved for its unfilled quantity. Each fill updates the paused run's trade history, position, and P&L as it happens. The trader can choose soft close to cancel outstanding orders and keep the shares already bought.

Market data received during a pause counts toward the run's indicators. The trader can inspect a signal from that interval and see that the run was paused. Resuming never submits an order for a past signal. The strategy makes its next trading decision on the first new input after resume. For the moving-average example, that input is the next completed candle.

In the later paper mode, if the market feed drops while an order is open, pause the affected run. Show the gap, the order, and any cash still reserved. Record a simulated fill during the gap only when recovered market data supports it under the run's original fill rules. Restoring the feed leaves the strategy paused until the trader reviews the gap and chooses to resume or stop.

### Stopping a strategy

Cancelling a strategy's outstanding orders requires stopping that strategy. Both close modes stop new strategy orders, cancel its outstanding orders, and release their remaining reservations as the simulator confirms cancellation. Fills that arrive before cancellation count toward the position to close. Other strategies continue running.

- **Square-off close.** Sell the shares still owned by the stopping strategy. If only part of the sale fills, show the remaining shares and keep the close in progress until the position is flat.
- **Soft close.** Keep the remaining shares in the trading account under the stopped strategy's name. Show their quantity and current value. The trader can later choose square-off to sell them.

When a soft close completes, record the run's realized P&L, its charges, and the value and unrealized P&L of any remaining shares. Keep that result in the run history. Show subsequent gains or losses on those shares separately, measured against their value at the close. Include any later sale charges in that subsequent result.

For the 100-share buy with 20 filled, both modes cancel the remaining 80. Square-off close sells the 20 through the simulator. If no more shares fill before cancellation, soft close leaves the 20 under the stopped strategy's name.

## Product workflows and acceptance criteria

### Reading a replay result

A strategy can use candles before the selected start time to warm up its indicators. Orders and P&L begin inside the selected range. If history is insufficient, show the first candle on which the strategy had enough data to act, or indicate that it never did.

For a single-stock replay, show the strategy's net return and largest drawdown alongside buying and holding the same stock over the same dates, with the same starting cash, slippage, and charge rules.

For multi-stock replays, compare the strategy with buying and holding the original stock pool. Split starting cash equally among the selected stocks, even if the strategy later trades only a subset. For each stock, buy as many whole shares as its budget covers at the first available open in the range, including slippage and charges. Keep the remaining cash and sell at the strategy's replay cutoff.

Label the measure "drawdown at candle closes". At each close, value cash and open positions together. Report the largest percentage decline from a preceding peak for both the strategy and the benchmark.

For win rate, count one trade from a run's first buy through its sale of the last share of that stock. Keep individual fills visible. A trade wins when sale proceeds exceed purchase costs after all charges. If a forced sale closes the trade, include it only in the count that allows forced exits.

Report wins and closed trades for two groups: trades closed by the strategy, and all closed trades including forced square-offs. If four strategy exits earned money and a forced exit lost money, show 4 of 4 and 4 of 5 respectively. Final net P&L includes every trade and its charges.

A trader can rerun a saved result with its original strategy version, settings, and historical data, including warm-up candles and gaps. A replay using corrected history creates a separate result.

"Run again with changes" starts from the saved run's data and settings. Save the new result separately and show the changed settings alongside both results.

### Inspecting a run

When a trader expects a trade, they can select the candle from that run even if the strategy placed no order. The run shows the inputs the strategy used and its decision. If missing data prevented the strategy from evaluating the rule, the run identifies the missing input.

| A trader wants to… | Observable outcome |
|---|---|
| Open Trend Buddy | The strategy dashboard opens first. Each running strategy shows its current limit, cash available to trade, blocked cash, and P&L after charges. Selecting a strategy opens its signals, orders, and fills. |
| Import my historical candles | Before starting a replay, inspect the recognized stock, date range, candle interval, and gaps for each imported series. |
| Inspect a market | Select an instrument, venue, timeframe, and range. View historical OHLCV candles and distinguish a missing interval from a quiet or closed market. Re-importing an overlapping range preserves a single candle for each interval. |
| Add my own strategy | The trader supplies the rules. The replay supplies historical prices, volume, and indicators derived from them. Validate the inputs, save a version, and inspect its entry, exit, or hold signal for a known sequence of inputs. Earlier runs remain attributable to their original version. |
| Test an idea | Select a strategy version, one or more stocks, timeframe, date range, starting capital, fees, and slippage. Inspect simulated fills, trade history, equity over time, P&L, drawdown, and win rate. Replaying fixed inputs and assumptions produces the same result. |
| Review a strategy's runs | Select a strategy and see each run's version, mode, dates, and status. Open any run to see its signals, orders, fills, charges, and performance figures, including P&L after charges, equity over time, drawdown, and win rate when there are closed trades. Starting another run of the same version preserves the earlier run's history and statistics. |
| Compare two runs | Show their settings, trades, charges, net P&L, and largest drawdown side by side. Highlight differences in date range and starting capital. |
| Operate a strategy on incoming data (later release) | Start a strategy version in paper or live mode. While it runs, Trend Buddy places and amends orders without per-order approval. The trader can inspect status and logs, pause the run, or stop it with a square-off close or a soft close. Follow a signal through execution, including rejection, partial fill, or cancellation. After a disconnect, the runner reconciles outstanding work before resuming execution. |
| Run strategies together | The trader allocates ₹30,000 to A and ₹20,000 to B. With ₹50,000 available in the account and no prior commitments, the engine rejects B's ₹25,000 buy including charges. A can fund a ₹25,000 buy. Both can hold the same stock, and each can sell only its own shares. Stopping one run cancels only that run's outstanding orders. Break down each strategy's net P&L by stock after charges, including stocks it previously traded. The contributions sum to the strategy's net P&L. Show each strategy's allocation and net P&L alongside the combined account P&L. Calculate account return on all starting cash, including unallocated cash. |
| Review an account | Inspect orders, executions, holdings, positions, cash, margin or buying power, and realized and unrealized P&L. Portfolio views combine broker account state with stored execution history and identify the time of the snapshot. Watchlists and active-run summaries support ongoing monitoring. |
| Check sector risk across existing investments (later release) | Show the amount and share of the selected account in each sector. Estimate the change in the selected account's value for a stated sector price move, with other holdings held flat. For example, ₹3 lakh in bank shares in a ₹10 lakh account gives banks a 30% weight. A 10% fall in those shares would reduce account value by ₹30,000, or 3%. |

## Responsibilities and boundaries

The [first-release technical specification](TECHNICAL-SPEC.md) maps the historical replay workflows to tools and defines the acceptance test for the preferred simulator.

The table assigns responsibilities to modules in the Python and Rust application. NautilusTrader is a candidate for running strategies and simulating execution. Its sandbox can match orders against incoming market data. Its documented native Rust workflow compiles the strategy before running it. The engine choice and the division of work between it and Trend Buddy remain open. [Sandbox execution](https://nautilustrader.io/docs/latest/concepts/backtesting/trade-execution/#sandbox-configuration) · [Running Rust strategies](https://nautilustrader.io/docs/latest/concepts/rust/#running-rust-components)

| Component | Owns | Reason for the boundary |
|---|---|---|
| Data ingestion | A local Python tool fetches historical candles. The Rust app validates uploaded snapshots, stores revisions and reports gaps. Live market updates and backfill belong to a later release. | The paper simulator needs available prices and quantities. Charts, indicators, and strategies need the same candle history after a repair. |
| Broker gateway · Python | Provider adapters, broker-sourced feeds, place/modify/cancel and order lookup, executions, holdings, positions, balances, and provider error translation. Persists execution state through the storage module. | Broker-specific behavior stays behind one interface that paper and live adapters can implement. |
| Storage module · Rust | Owns PostgreSQL access through SQLx, schema migrations, indexes, range queries and transactions. | Consumers use domain operations so the database can be replaced later. |
| Indicator engine · Rust | Validates indicator names and parameters, reads candle ranges, and returns timestamped series. Calculations can be stateless or cached. | A chart and a strategy asking for the same calculation should agree. |
| Strategy engine | Loads a trader's strategy version, validates its declared inputs, and runs its rules on incoming events. | Backtests and paper runs should use the same strategy version. |
| Backtesting · Rust | Historical replay, simulated fills and costs, equity curve, performance metrics, and persisted results. | The fill model and its assumptions must be inspectable when interpreting returns. |
| Risk management engine | Applies allocation changes immediately, includes each strategy's settled trading results and charges in its buying power, reserves cash, and checks share ownership on sell orders. | An order must fit the strategy's own funds or positions and the account's available balance. |
| Live runner · Python | Run lifecycle, event subscriptions, strategy evaluation requests, submission of orders that pass the risk engine's checks, recovery and run logs. | Each order can be traced to the signal and run that requested it. |
| Portfolio analytics · Python | Account and strategy summaries, exposure by sector, estimated losses under sector price moves, P&L, performance history, and watchlist metrics. | Reporting needs both account snapshots and historical executions. |
| Application API · Rust | Authenticated HTTP/JSON queries and commands, SSE replay updates, and dependency health. | The browser needs a stable entry point to replay controls and results. |
| Dashboard · Svelte and TypeScript | Market charts, strategy versions, backtest results, order book, portfolio and run controls. Shows connection state and degraded dependencies. | Calculations and trading decisions stay on the server; the dashboard uses application queries and commands. |

## Records and contracts

- **Market data.** An instrument identifies a symbol on a venue, with asset class, currencies and applicable tick and lot sizes. Key each candle by instrument, timeframe and timestamp. Preserve OHLCV, source and data classification. Support range reads and latest-candle lookup. Exchange timestamps must map consistently to UTC and price and quantity must retain decimal precision.
- **Research.** A strategy version identifies its instruments, inputs, parameters, rules and lifecycle state. Each backtest retains access to its original dataset revision and associates it with the strategy version, simulation settings, fill history, equity points and summary.
- **Execution.** Keep order intent, broker status, individual fills, positions, and portfolio snapshots distinct. A single order can fill in several parts. Retain account, instrument, strategy/run association and event times so account history can be reconstructed and attributed.
- **Interfaces.** Keep domain terms and versioned storage contracts consistent across Python and Rust. Define shared command, query, error, pagination, event, stream, and health envelopes. Report process health separately from readiness to serve dependencies. Specify what clients can retry and how repeated messages are identified.

## Proposed delivery order for the broader product

1. **Foundations and persistence.** Establish the runtime, PostgreSQL migrations and storage operations. Upload a candle snapshot and read an ordered range from the saved revision.
2. **Broker and ingestion.** Establish the broker interface and a paper adapter. Import historical data, then handle incoming candles, reconnects and repairs. Exercise overlapping imports, rejects, partial fills, downtime and persistence failures.
3. **Indicators, strategies, and replay.** Verify indicator values against fixed candle fixtures. Feed those outputs to a versioned rule, then replay a short history with hand-checkable signals, fills, fees and ending equity.
4. **Runner and analytics.** Drive the same evaluator from incoming candles, reconcile broker outcomes, and calculate the resulting portfolio view. Demonstrate pause, resume or restart behavior and recovery with an outstanding order.
5. **Public API, MCP and UI.** Expose the workflows through the application API. Verify access control, streaming, tool discovery, and degraded-service behavior. Exercise a trader journey from selecting a market to inspecting the result of a run.

Test the module boundaries and calculations. Use a disposable PostgreSQL database for persistence tests and trace each replay event to its run.

## Development conventions

Use Python 3.12 with uv and Rust with Cargo. Keep PostgreSQL migrations with the Rust storage module and use PostgreSQL in development. Keep configuration defaults separate from local overrides.

## What the first implementation established

The previous checkout contained shared contracts, a PostgreSQL-backed gRPC storage service, migrations, seeds and a Compose runtime. Uncommitted work added a paper broker with order and portfolio routes and a Python `yfinance` historical importer that normalized candles and wrote them through gRPC. The Vue screen charted gateway probe telemetry. The indicator, strategy, backtest, live-run and analytics services primarily exposed health endpoints. These details record what was tried; the workflows above describe the intended product.

## Decisions for the next revision

- Which NSE stock should the first paper run use? Which feed supplies live quotes with quantities and trade updates on terms that cover this personal simulator?
- What constitutes a complete candle for that market? Set session calendars, timestamp conventions, corporate-action adjustment, gap policy and retention before comparing strategy results.
- How does the trader add and identify a revision of their own strategy so earlier runs can still be reproduced?
- How should the simulator model order arrival time and fills for resting limit orders given the selected feed? How should it recover outstanding orders after a restart?
- How should the risk management engine estimate a market buy's reservation when quotes are stale or offers change?
- Which opening cost details does the trader need to enter for P&L on existing holdings? When does the trader need to see an actual broker portfolio in a separate view?
- For a later live release, which broker and account model should Trend Buddy support? Define order sizing, limits and recovery from ambiguous submissions.
- Which service capabilities should MCP expose for inspection or control, and who can invoke them? Which direct client commands, if any, require confirmation?
