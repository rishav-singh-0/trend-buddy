# Trend Buddy

[Design and screen flows](DESIGN.md) · [Technical specification](TECHNICAL-SPEC.md) · [Glossary](../GLOSSARY.md)

## Product intent

Trend Buddy is an open-source tool for traders who write their own strategies. It lets a trader test a strategy on historical data, run it on incoming data with simulated money, and trace each order and fill to the strategy version and inputs behind it.

## End-product scope

Trend Buddy is a private, desktop-first browser app for one configured GitHub user who writes strategies in Rust. The trader can backtest strategies against historical NSE cash equities and operate strategies on paper with live candlestick charts. Paper operation requires a suitable market data feed. Show the execution mode on every result.

The trader chooses stocks and a date range for a backtest. Starting from Strategies checks the selected version's required inputs and fetches missing historical data automatically. It also tries to fetch the version's preferred pre-range warm-up candles without making them a condition for launch. The moving-average strategy evaluates the crossover at each candle close. The trader can inspect holds, skipped evaluations, and next-open fills, then change a lookback and run it again.

Simulated orders follow Zerodha cash-and-carry rules. The trader pays for purchases in full and can hold shares overnight. Zerodha applies intraday brokerage when the trader buys and sells the same shares on the same day. [Zerodha product definitions](https://support.zerodha.com/category/trading-and-markets/charts-and-orders/order/articles/what-does-cnc-mis-and-nrml-mean)

The release includes private historical backtesting, live candlestick charts, paper trading on a permitted live feed, and real-money NSE cash-equity execution through Zerodha. Historical backtesting is the first implementation priority. Interactive Replay is future work.

### Settings

Provide separate lists for the workspace’s live data provider, historical data provider, and execution broker. A connected broker can appear in either data list where it offers eligible coverage; selecting an execution broker does not change either data selection. Offer yfinance as a historical fallback, never as a live paper quote source. Normal paper deployment uses incoming quotes, not recorded playback. If the workspace has no eligible live paper connection, show one setup message with a link to Settings.

### Dashboard

Open Dashboard to review the latest holding account totals, explore holdings by portfolio snapshot, and inspect deployed paper strategies and their orders. The dashboard also surfaces paper runs and orders that need attention and keeps recent backtests accessible. The [Dashboard frontend specification](DASHBOARD-SPEC.md) defines the approved layout, calculations, controls, and states.

### Broker connection and market data

The first real broker connection is Zerodha. The trader can connect it for holdings, market data, and order execution, and can select a different market data source without changing the connected broker. Connecting a broker does not authorize a live deployment. The app tracks only real orders it placed; orders placed manually at the broker or by another app do not appear in Trend Buddy's order book, counts, or run statistics. The broker release covers Longterm (CNC), Intraday (MIS), and MTF with Market, Limit, Stop-loss limit, and Stop-loss market orders, subject to account, instrument, and broker eligibility. It is not limited to a pilot strategy, symbol, or product.

### Insights

Open **Insights** from the workspace navigation to see a heatmap for a fixed set of NSE sector indices. Select **Day**, **Week**, or **Month** to compare rolling returns over 1, 5, or 21 trading sessions. Tiles show the sector name and signed percentage change. Tile area reflects the magnitude of the move, and color shows its direction. Show the market data timestamp and distinguish missing coverage from a flat return.

Use a conversation to tell the AI what to cover in future Insights reports. The trader chooses the topics in their own words and can add, revise, or remove instructions whenever they want. Show the saved report brief so the trader can confirm what future reports will cover. Generate a report when Insights first loads usable data, whenever its market data changes, or when the trader requests a new report after editing the brief. Show when the current report was generated and the period and data it used.

Opening or reloading Insights within one hour of the last successful market data refresh reuses the cached data. An open page checks when that hour expires. While Insights is closed, automatic refresh and reporting wait for the next visit. If the trader returns the following day, the page requests fresh data. Show when cached data is stale and when a refresh fails. The market data timestamp reflects the actual observations, including when the market is closed.

### Strategy library

The library shows one card per strategy. A card opens a configuration dialog for choosing a strategy version, selecting or editing a preset, and choosing symbols. The version selector stays available while configuring the strategy. Changing versions shows the selected version's settings and presets; it does not move or reinterpret an existing preset. To reuse values on another version, explicitly copy them and review the target version's settings before saving. A favorite belongs to the strategy. Deleting a preset does not delete its strategy or historical runs.

For a fresh configuration, default to the newest runnable version and let the trader select an older available version. When opening a preset or rerunning a result that refers to an unavailable version or build, identify what is unavailable instead of silently substituting it. Backtest setup and the saved result identify the exact compiled build.

The first release configures existing compiled Rust strategies; it does not author new rules in the browser. Each strategy version declares the inputs and settings it supports. Show advanced settings only when the selected version supports them. See the [strategy authoring decision](adr/0003-rust-strategies-for-replay.md).

**Continue to backtest** creates a draft with the selected strategy version, effective parameters, and resolved symbols. Backtest setup owns the historical dates, candle snapshot revisions, starting capital, and execution costs. Keep the draft while the trader imports candles or when setup fails. Later changes to a preset or basket do not silently change the draft; the trader can explicitly reload those inputs. The trader reviews and starts the backtest in Backtest setup.

**Continue to deploy** carries the selected strategy version, effective parameters, and resolved symbols to Deployment review. There the trader selects the paper account or a specific broker account and explicitly confirms the start. Use a single deployment action without separate Backtest, Paper, or Live readiness subheadings. Explain destination-specific blockers in the review. A saved backtest or paper result is not required to start a deployment. Deploy monitors and controls existing runs; switching account views does not start a run, send an order, or change a run's destination.

Every backtestable compiled strategy version must also be selectable for deployment. Adding a strategy version must not require adding its name or symbols to a deployment allowlist. A deployment can still be blocked by a missing required input or an incompatible execution destination. Report the specific blocker; do not silently substitute a strategy, symbol, or feed.

A deployment keeps its selected build, settings, symbols, data sources, and execution destination. Changes to presets, builds, or data-source assignments apply to new deployments. Existing orders and positions stay with the deployment that owns them.

Changing parameters for a backtest does not update a saved preset. **Update preset** and **Save as new preset** are separate, explicit actions.

Choose symbols individually or from a reusable symbol basket. A basket can be used with different strategies; a strategy preset stores parameter values, not basket membership. Advanced options may use inputs declared by the selected strategy version. Dependencies on signals from other strategies are out of scope for the first release.

### Generate a strategy

As an extension to the compiled Strategies library, **Generate** accepts a description of the behavior the trader wants. If an available strategy can express it through settings alone, show why it matches, the suggested settings, and any limitations. **Use this strategy** opens configuration with those values. It does not save a preset or change the library.

If no strategy fits, or the trader explicitly asks for new rules, **Generate** adds the new strategy to the library immediately and starts the repository-backed build workflow without a separate approval or **Add strategy** step. The card shows the proposal's rules, required data and symbols, parameters, assumptions, and build status. The strategy is not runnable until the deployed catalog contains its verified build. If generation or verification fails, keep the draft and show what needs fixing. Generation does not start a backtest or deploy a paper run.

If the requested rules need capabilities the runtime does not support, show the missing requirements and keep the proposal blocked. Let the trader revise it without silently replacing the requested rules, adding providers, or extending the execution runtime.

Generate from the library recommends an existing strategy or creates a new one. **Generate a new version** on an existing strategy adds a draft revision on the same card. The previous verified version stays runnable while its replacement builds, and presets stay attached to the versions they were saved for.

Show **Building**, **Awaiting deployment**, **Ready to backtest**, or the reason a build failed or is blocked on the strategy card. **Retry** starts a new attempt for that proposal without making another card. Repeated submissions of the same generation request must not create duplicate cards or build jobs.

### Screener and symbol baskets

The first Strategies release supports manually created baskets without depending on Screener. When Screener is available, its **Save selected as basket** action creates the same kind of basket. Strategies uses the same picker either way and does not execute the filter.

Use **Screener** to filter symbols and select some or all matches to save as a new symbol basket. Save the filter criteria alongside the chosen symbols, so the trader can reopen, edit, and rerun the filter without rebuilding it. Rerunning shows which saved symbols still match, which no longer match, and which matches are new. The existing basket membership changes only when the trader explicitly saves their selection.

The first Screener uses completed daily candles for price, volume, and a small set of technical indicators. Show the data date and missing coverage. Fundamental filters follow once a reliable source and the availability time of each value are established.

For interaction references, see [Screener.in's saved queries](https://www.screener.in/guides/creating-screens/) and [Chartink's scanner guide](https://chartink.com/articles/scanner/scanner-user-guide/).

### Backtesting

Backtesting and Replay are separate features. Backtesting runs a configured strategy simulation over a historical range to completion without requiring the trader to step through market time. Open **Backtests** to see running and previously run backtests. Open a completed run to see its saved statistics and benchmark comparison without entering Replay.

Backtests have their own API, run lifecycle, and saved results. They process their inputs in batches on the server, without calling Replay endpoints, creating a Replay run, updating a Replay cursor, or waiting for an active Replay to finish. Judge backtest performance by start-to-result time on representative historical workloads, not by parity with Replay.

The strategy library targets ten different kinds of strategies. Eligible execution modes depend on the version and its required inputs; not every strategy needs to support Replay or Backtesting. For example, a strategy that requires live news can run on incoming events without a Replay implementation. It is not eligible for historical backtesting unless its required inputs are available as of the historical decision times.

### Strategy inputs and accounts

The selected stocks form the backtest's stock pool. A strategy can trade a fixed stock, evaluate stocks independently, or change which stocks it trades during the run. For example, it can select several stocks in the morning and replace one when its rule triggers. It can use only inputs available at that point in the simulation.

When a backtest starts, record the selected strategy version and exact compiled build, effective parameter values, ordered stock pool, candle snapshot revision per symbol, dates, starting capital, and execution costs. Later edits to presets, baskets, or cost profiles do not change that backtest. If an original input needed to reproduce it is unavailable, show which input is missing rather than substituting a newer one.

A basket selected after the backtest start date can be used as a fixed stock pool for an exploratory backtest. Identify that timing in setup and on the saved result. Do not present it as a historical test of the screen, which would require evaluating the filter using only information available at each historical selection date.

Changing the selection leaves existing shares and open orders in place unless the strategy requests a sale, cancellation, or amendment. The run records each selection decision with its timestamp, previous and resulting selection, and input values, including decisions that produce no order.

If a strategy allows a partial pool, it can evaluate the available stocks. The run records each excluded stock and the input it lacked. If the rule cannot run without an input, record a skipped evaluation.

The current snapshot-based workflow checks declared coverage before launch. The [new time-series workflow](TECHNICAL-SPEC.md#market-data-fetching) instead checks the required candles for the selected period and fetches missing data before starting. If any required data is still missing, show the affected symbols and ranges and do not start the backtest. The trader can change the dates or stock selection and submit a new request; never drop a stock silently.

Each backtest starts with its own simulated backtest account, the selected starting cash, and no positions or orders. Strategies in the same backtest share that account.

### Future work: Replay

Replay is the separate interactive workflow for stepping through historical market time and inspecting candles and available events at a chosen point. Moving the replay cursor does not start or rerun a backtest or change a saved backtest result.

#### Replay navigation

Support chart timeframes of 1 minute, 5 minutes, 15 minutes, 1 hour, 1 day, and 1 week. Changing timeframe preserves the replay cursor, strategy inputs, fills, and results. Aggregate larger candles using data at or before the cursor, including for unfinished candles. Use finer source data when available. Mark unsupported intervals as unavailable. For example, daily candles cannot supply one-minute prices.

Step forward or backward by one playback interval. Next event moves to the next recorded strategy or execution event. Stepping backward restores the earlier chart, events, balances, and positions. When Replay is inspecting recorded events, stepping and skipping to the same time show the same recorded state.

### Historical simulation rules

A market order triggered at a candle close fills at the next scheduled candle open with the recorded slippage when that candle is present. Keep order and fill timestamps, price, quantity, charges, and the matching assumption available for inspection. Label generated liquidity as simulated. A one-minute candle contains aggregate prices and volume and cannot establish the spread or available quantity at order arrival.

At the end of the selected range, cancel outstanding orders before squaring off the shares actually held. A signal on the final candle stays visible with the reason it could not fill. Price each forced sale at the last available candle's close adjusted for slippage. Show the candle time, label the sale as an end-of-backtest square-off, and include the sale and its charges in final P&L.

If the next expected candle within a trading session is missing, a market order due at its open expires unfilled. Record the missing interval as the reason.

If a market order from an earlier session is due at the first scheduled open of a later session and that opening candle is missing, keep it pending. Use the first subsequent observed candle's open for that stock, with the recorded slippage. Record the missed opening candle and the candle used for the fill. Cancel any remaining intent at the end of the backtest.

For a buy limit already open when a candle begins, use the open adjusted for slippage if it opens below the limit. Cap the fill price at the limit. Otherwise, fill at the limit only if the low falls strictly below it. For sells, an open above the limit uses the open adjusted for slippage, with the limit as a floor. Otherwise, fill at the limit only if the high exceeds it. A touch alone leaves the order open. Label these fills as simulated.

The labeled synthetic Infosys gap fixture has 362 one-minute candles on 27 November 2026. The timestamps jump from 15:15 to 15:29 IST. The backtest can finish with that gap. For each stock and candle interval, log the expected, observed, and missing candle counts over the selected range, using scheduled trading intervals. List the first and last missing timestamp and count for each gap. In the fixture, 13 one-minute candles are missing from 15:16 through 15:28 IST inclusive. Record the time and required input for each skipped evaluation so the trader can distinguish missing candles from decisions affected. Decisions with complete inputs continue. A rule that needs five consecutive one-minute candles waits until it has five again before evaluating.

Zerodha is the reference for order behaviour and charges. Historical backtesting simulates market and limit orders under the recorded fill assumptions. Paper runs use incoming bids, offers, and trade updates. For each simulated fill, the trader can inspect the time, quantity, price, charges, and market data behind it. The simulator also shows partially filled, open, and rejected orders. [Zerodha charges](https://zerodha.com/charges/)

### Cash and position rules

An open buy order blocks cash against the requesting strategy's allocation. For a limit order to buy 100 shares at ₹250, it blocks ₹25,000 plus estimated charges. If 20 shares fill at ₹250, the account pays ₹5,000 plus applicable charges. The unfilled 80 still block ₹20,000 plus estimated remaining charges. The dashboard excludes that blocked amount from cash available to trade.

The trader sets the trading account's starting cash, called its trading quota. Strategies can use only that account's funds and their own positions.

In Local and Remote Paper, each sale makes its net proceeds available immediately after the fill. Label this as simulated. Apply later charge adjustments once, without crediting the sale again. Strategy allocations and open reservations still limit buying power.

For Live, show settled cash, eligible broker buying credit, and blocked funds separately. Available buying power includes settled cash and eligible credit, less reservations. Keep pending proceeds attributable to the sale that created them. When proceeds settle, replace their credit with settled cash without counting the proceeds twice. Settled gains and losses change what each strategy and the account can spend. A strategy's buying power still depends on its own allocation.

The trader sets each strategy's starting allocation. Each strategy can reinvest its own settled profits. Trading losses, brokerage, transaction taxes, and other charges reduce that strategy's buying power. Each charge counts once. For example, A starts with ₹30,000 and B with ₹20,000. A closes a trade with ₹5,200 in gross profit and ₹200 in total charges. Once the proceeds settle, with no other positions or orders, A can use ₹35,000 and B can still use ₹20,000. An unrealized gain adds no spendable cash.

For an account-day charge shared by multiple runs, split it among the contributing fills in proportion to their applicable transaction values. Apply a consistent rounding rule and reconcile the attributed amounts to the original account charge. When a backtest date has no verified tariff, require the trader to choose a named simulation cost profile for a costed backtest. Show that profile with the saved result.

A buy, including estimated charges, must fit both the unused portion of the strategy's current limit and the account's available buying power. The risk management engine checks both balances and reserves the amount in one operation before sending the order to the simulator. Reserve a queued market buy at the signal close with recorded adverse slippage and estimated charges. At the due open, recheck the full order cost before matching. Reject the full order if the account or strategy cannot pay, record the reason, and release its reservation on terminal confirmation.

A manual limit change takes effect immediately. If A has ₹18,000 in positions and ₹4,000 blocked for one open buy, a cut to ₹20,000 leaves ₹2,000 for the order, including estimated charges. The engine amends the order to the largest unfilled quantity that fits. It releases only the excess after the simulator confirms the amendment.

If the new limit cannot fund one share, the engine stops the strategy and cancels its outstanding orders. Cash stays blocked until the simulator confirms cancellation. If the paper run still owns shares after any final fills, the trader can soft-close or square off that run.

Two strategies can buy the same stock independently. If A buys 10 Infosys shares and B buys 5, the trading account shows 15. B can sell its 5. The engine rejects a sell order from B for 6 even though the account owns enough shares to cover it. Each fill stays attributed to the strategy and run that placed the order.

### Paper operation

For paper runs, the market feed must permit paper trading. Zerodha's published Kite Connect terms prohibit using its APIs or live data for mock trading apps. The choice of a feed for the simulator remains open. [Kite Connect terms, section 2(a)](https://kite.trade/terms/)

Upstox lists private paper trading by an account holder as a permitted use of its feed. NSE's data policy also restricts supplying exchange data to individuals engaged in virtual trading or simulation. Whether the Upstox permission covers this specific NSE use is an open question when choosing a provider. [Upstox API usage policy](https://upstox.com/developer/api-documentation/api-usage-policy/) · [NSE data policy, section 7.4](https://nsearchives.nseindia.com/web/sites/default/files/inline-files/NSE_Data_Sharing%26Usage_Policy.pdf#page=6)

Paper market orders are immediate-or-cancel against the fresh observed bid or offer. Paper runs share that quote's remaining displayed quantity, so the same displayed shares cannot fill two orders. Cancel any unmatched shares and release their reservations on confirmation. Keep the quote and matching outcome in the run record.

The first deployment on each Paper account explicitly selects **Zerodha**, **Groww**, or **None**. All strategies on that account use the same versioned tariff. Reject a conflicting choice. Local Paper and Remote Paper select independently. Preserve pre-tariff runs without retroactive fees. **None** is the charge-free simulation option, not a default for a missing or unsupported tariff. The tariff is a simulation input, separate from the actual broker connection and the selected market data source. Pin the selected tariff version to the run. Apply its charges to cash and buying power and show net results; a costed run must not silently fall back to a gross-fill ledger.

A new paper run starts with no shares, orders, or trades, and zero P&L, even if it uses the same strategy version. It uses the strategy's remaining buying power in the shared account. Starting it adds no cash. Only one run per strategy can be active at a time. Different strategies can run at the same time, and runs continue on the server after the browser closes.

If run 1 kept 20 shares after a soft close and run 2 buys 5, the strategy holds 25 shares in total. Run 2 can sell at most 5. To sell the other 20, square off run 1.

A paper run keeps the strategy parameters it started with. Editing a strategy preset affects future runs. Changes to the strategy allocation still take effect immediately.

Pausing and resuming continues the same run. After resuming, the trader sees the same start time, positions, trade history, and cumulative P&L. Only starting a new run creates a fresh record.

While paused, the strategy places no new orders. Pause all paper runs applies this behavior to every active paper run in the account. Existing orders remain eligible to fill. An open buy keeps cash reserved for its unfilled quantity. Each fill updates the paused run's trade history, position, and P&L as it happens. The trader can choose soft close to cancel outstanding orders and keep the shares already bought.

Market data received during a pause counts toward the run's indicators. The trader can inspect a signal from that interval and see that the run was paused. Resuming never submits an order for a past signal. The strategy makes its next trading decision on the first new input after resume. For the moving-average example, that input is the next completed candle.

If the market feed drops, pause affected paper runs. Show the gap, the order, and any cash still reserved. Record a simulated fill during the gap only when recovered market data supports it under the run's original fill rules. Restoring the feed leaves the affected run paused until the trader reviews the gap and chooses to resume or stop.

<a id="stopping-a-strategy"></a>

### Closing a paper run

Both close modes stop new orders from the selected paper run, cancel that run's outstanding orders, and release their remaining reservations as the simulator confirms cancellation. Fills that arrive before cancellation count toward that run's position. Other runs keep their own orders and positions.

- **Square-off close.** Sell the shares still owned by the selected run. If only part of the sale fills, show the remaining shares and keep the close in progress until the position is flat.
- **Soft close.** Keep the remaining shares in the paper account under the selected run. Show their quantity and current value. The trader can later square off those shares from that run.

When a soft close completes, record the run's realized P&L, its charges, and the value and unrealized P&L of any remaining shares. Keep that result in the run history. Show subsequent gains or losses on those shares separately, measured against their value at the close. Include any later sale charges in that subsequent result.

For the 100-share buy with 20 filled, both modes cancel the remaining 80. If no more shares fill before cancellation, square-off close sells the 20 through the simulator and soft close retains the 20 under the selected run.

## Product workflows and acceptance criteria

### Reading a backtest result

A strategy can declare a target count of completed candles before the selected start to warm up its indicators. Use available warm-up candles even if fewer than requested, and start without them if none are available. Orders and P&L begin inside the selected range. If history is insufficient, show the first candle on which the strategy had enough data to act, or indicate that it never did. Required historical inputs declared separately still block launch if missing.

For a single-stock backtest, show the strategy's net return and largest drawdown alongside buying and holding the same stock over the same dates, with the same starting cash, slippage, and charge rules.

For multi-stock backtests, compare the strategy with buying and holding the original stock pool. Split starting cash equally among the selected stocks, even if the strategy later trades only a subset. For each stock, buy as many whole shares as its budget covers at the first available open in the range, including slippage and charges. Keep the remaining cash and sell at the backtest cutoff.

Label the measure "drawdown at candle closes". At each close, value cash and open positions together. Report the largest percentage decline from a preceding peak for both the strategy and the benchmark.

For win rate, count one trade from a run's first buy through its sale of the last share of that stock. Keep individual fills visible. A trade wins when sale proceeds exceed purchase costs after all charges. If a forced sale closes the trade, include it only in the count that allows forced exits.

Report wins and closed trades for two groups: trades closed by the strategy, and all closed trades including forced square-offs. If four strategy exits earned money and a forced exit lost money, show 4 of 4 and 4 of 5 respectively. Final net P&L includes every trade and its charges. Show win rate as unavailable when there are no closed trades.

A trader can rerun a saved result with its original strategy version, settings, and historical data, including warm-up candles and gaps. A backtest using corrected history creates a separate result.

"Run again with changes" starts from the saved run's data and settings. Save the new result separately and show the changed settings alongside both results.

### Inspecting a run

When a trader expects a trade, they can open the strategy decision from the run's event sequence even if the strategy placed no order. The decision shows inputs and reason. A skipped evaluation identifies the missing input.

| A trader wants to… | Observable outcome |
|---|---|
| Open Trend Buddy | The dashboard opens first. Review portfolio totals and holdings exposure, see deployed paper strategies and review their orders, and open recent backtests. Each running strategy shows its current limit, cash available to trade, blocked cash, and P&L after charges. Selecting a strategy opens its signals, orders, and fills. Link in-app alerts to the affected run and order activity. |
| Import my historical candles | Before starting a backtest, inspect the recognized stock, date range, candle interval, and gaps for each imported series. |
| Inspect a market | Select an instrument, venue, timeframe, and range. View historical OHLCV candles and distinguish a missing interval from a quiet or closed market. Re-importing an overlapping range preserves a single candle for each interval. |
| Add my own strategy | The trader supplies the rules. The historical simulation supplies historical prices, volume, and indicators derived from them. Show a plain-language summary, required inputs, and declared parameters. Show units and defaults where applicable and validate the values before starting. Save and duplicate named presets for the version, or restore its defaults. Declared controls can include lookbacks, sizing, session windows, stops, targets, and cooldowns. Earlier runs remain attributable to their original version. |
| Test an idea | Select one or more compiled strategy versions, one or more stocks, timeframe, date range, starting capital, fees, and slippage. Inspect simulated fills, trade history, equity over time, P&L, drawdown, and win rate. Rerunning a backtest with fixed inputs and assumptions produces the same result. |
| Review a strategy's runs | Select a strategy and see each run's version, mode, dates, and status. Open any run to see its signals, orders, fills, charges, and performance figures, including P&L after charges, equity over time, drawdown, and win rate when there are closed trades. Starting another run of the same version preserves the earlier run's history and statistics. |
| Compare two runs | Show their settings, trades, charges, net P&L, and largest drawdown side by side. Highlight differences in date range and starting capital. |
| Start a backtest with missing history | Select a strategy that requires daily candles for a stock with only one-minute data in storage. Starting the backtest automatically requests daily candles and verifies required coverage. An initial cache miss is progress, not a launch error. Missing optional warm-up candles do not block launch. |
| Fall back for incomplete history | If the primary provider cannot cover the required historical range for a stock at the required interval, try yfinance for that entire range when fallback is enabled. Do not combine partial results from different providers or switch providers solely because optional warm-up candles are missing. |
| Deploy from Strategies without source setup per stock | In a workspace with a connected, eligible live paper feed, select SMA crossover and ABB, or THERMAX and VBL. Deployment review resolves the selected instruments and their inputs automatically, shows the sources, and lets the trader confirm. No recording import or playback step is required. A test fixture does not satisfy this acceptance case. |
| Confirm a paper deployment after hours | With a connected feed that covers the stock, confirm while the exchange is closed. Show **Waiting for market open**. The strategy starts automatically when the session is open, warm-up is complete, and fresh inputs arrive; there are no orders or fills while waiting. |
| Operate a paper run when the feed is available | Start a compiled strategy version in paper mode after reviewing its effective settings. While it runs, Trend Buddy places and amends orders without per-order approval. The trader can inspect status and logs, pause the run, or stop it with a square-off close or a soft close. Follow a signal through execution, including rejection, partial fill, or cancellation. After a feed interruption, the runner reconciles outstanding work and waits for the trader to resume. |
| Run strategies together | The trader allocates ₹30,000 to A and ₹20,000 to B. With ₹50,000 available in the account and no prior commitments, the engine rejects B's ₹25,000 buy including charges. A can fund a ₹25,000 buy. Both can hold the same stock, and each can sell only its own shares. Stopping one run cancels only that run's outstanding orders. Break down each strategy's net P&L by stock after charges, including stocks it previously traded. The contributions sum to the strategy's net P&L. Show each strategy's allocation and net P&L alongside the combined account P&L. Calculate account return on all starting cash, including unallocated cash. |
| Review an account | Inspect orders, fills, run positions, available and blocked cash, and realized and unrealized P&L for the selected backtest or paper account. Identify the valuation time and attribute orders and positions to their runs. |

## Outside the product scope

Portfolio risk analysis beyond the dashboard's holdings breakdown, watchlists, MCP, derivatives, and external alert channels are outside the confirmed end-product scope. Live-news strategies do not imply historical news replay or backtesting support. In-app strategy authoring remains limited to the [repository-backed generation workflow](#generate-a-strategy).
