# Trend Buddy

Trend Buddy lets traders test strategies and see which run placed an order or holds a position.

## Language

**Strategy**:
The trader's rules for evaluating inputs and deciding when to trade.

**Stock pool**:
The ordered set of distinct stocks available to one **strategy run**. It can combine individual stocks and multiple **symbol baskets**. Different runs can share stocks.

**Watchlist**:
A named list of stocks to monitor in Explore. Its membership is independent of any **symbol basket**.

**Symbol basket**:
A named group of symbols independent of any **strategy**. Multiple strategies can use the same basket. A basket created through the **screener** keeps the filter criteria alongside the symbols the trader chose to include.

**Screener**:
The workspace where a trader filters symbols by selected criteria and chooses which matches to save in a **symbol basket**.

**Strategy version**:
A particular revision of a **strategy** that defines its rules, required inputs, and supported parameters.

**Strategy tag**:
A reusable label for the trading method or signal a **strategy version** uses, such as Momentum or Breakout.

**Strategy setup**:
A named combination of a **strategy version** and its parameter values, reusable for a **backtest** or **deployment**. The stock pool, dates, capital, execution costs and destination belong to the run, not the setup.

**Strategy proposal**:
A draft of trading rules, required inputs, parameters, and assumptions for a new **strategy** or a new revision of an existing one. A proposal is not runnable.

**Strategy run**:
One execution of a **strategy version**, with its own history and performance record.

**Backtest**:
A simulation of one or more **strategy runs** over a selected historical period under recorded fill assumptions. It runs to completion on the server and produces a saved result.

**Backtest warm-up**:
Completed candles before the selected start that initialize a strategy's indicators without trading. The strategy's target count is optional history, not a condition for starting the backtest.

**Candle series**:
The candles for one instrument from a given data source at a given interval and adjustment policy.

**Assigned data source**:
The market-data provider resolved for an instrument and a data purpose: live observations or historical candles. It is independent of the **broker connection** used for execution.

**Snapshot revision**:
A fixed set of completed candles available to a **backtest**, with its **exchange trading calendar** when known. Corrected candles or session hours belong to a new revision.

**Exchange trading calendar**:
The dated schedule of when a venue segment is open for trading. A closed date is different from an open session with missing candles.
_Avoid_: Financial calendar

**Historical instrument master**:
A dated, source-backed record of an instrument's eligibility for an exchange session type. The calendar defines hours; the master determines which profile applies. A saved snapshot pins the resolved windows, not a mutable reference to the master.

**Special session**:
A trading date whose exchange-published hours replace the regular hours. It may have separate continuous trading windows around a halt. A strategy may choose not to trade it even when the market is open.

**Backtest timeframe**:
The candle interval used as input by a **backtest**.

**Signal timeframe**:
The candle interval a **strategy version** uses to identify a trading signal. A strategy can use multiple intervals or no candles at all.

**Supported run timeframe**:
A candle interval the rules of a **strategy version** permit for a **strategy run**. A permitted interval is runnable only when the runner supports it too.

**Chart timeframe**:
The candle interval displayed on the chart. It can differ from the **backtest timeframe**.

**Simulated market session**:
A development or test session in which synthetic market ticks arrive as incoming data for a **paper run**, even when the exchange is closed. It never supplies a **live run**.

**Deployment**:
A **strategy run** that operates on incoming market data rather than replaying historical data. A **deployment** is either a **paper run** or a **live run**.

**Paper run**:
A **deployment** that simulates order execution in a **paper account**.

**Live run**:
A **deployment** that sends real orders to a brokerage account.

**Execution destination**:
The **paper account** or specific brokerage account that handles orders for a **deployment**. It is fixed for that deployment.

**Strategy decision**:
The outcome of a rule evaluation in a **strategy run**, including the reason and the input values the rule used. Holding is a decision even when the strategy places no order.

**Skipped evaluation**:
A rule evaluation that stops before a **strategy decision** because a required input is missing.

**Paper account**:
A persistent simulated **trading account** shared by **paper runs** and manual orders at one location. Local Paper and Remote Paper have independent balances, positions and orders. Track manual activity separately from each strategy and run.

**Broker connection**:
The trader's link to an actual brokerage account. The same connection can serve several purposes without selecting it for any of them. It is distinct from a **paper account**.

**Backtest cost profile**:
Reusable assumptions for simulated charges and slippage. A **backtest** records the effective values, not just the profile name.

**Paper broker tariff**:
The versioned simulation charge rules selected for a shared Paper account and pinned to each **paper run** on that account. **None** is an explicit choice to simulate without those charges, not a statement about the trader's **broker connection**.

**Backtest account**:
The simulated **trading account** dedicated to one **backtest**.

**Holding account**:
The real investment account shown in Portfolio. It includes holdings acquired through strategies, manual orders and trades outside Trend Buddy. Visibility does not grant a strategy control over those shares.

**Manual order**:
An order the trader places directly in Trend Buddy for paper or live execution without a **strategy run**. An order placed outside Trend Buddy is not a manual order in the app.

**Portfolio snapshot**:
A dated record of holdings in the **holding account**, with their invested amounts and values as of that date.
_Avoid_: Snapshot revision

**Holding horizon**:
The intended holding period attached to a holding. The dashboard recognizes long, mid, and short term and treats holdings with no period as untagged.

**Allocation basis**:
The amount used to weight holdings within a **portfolio snapshot**, either invested capital or value as of the snapshot date.

**Fund look-through**:
Attribution of part of a mutual fund holding to its underlying stocks using constituent weights.

**Stock exposure**:
The amount attributable to a stock through direct holdings and any included **fund look-through**.

**Trading account**:
An account that holds cash and records the positions of its **strategy runs**. A **paper account** and a **backtest account** are both trading accounts.

**Trading quota**:
The starting cash the trader allocates to the **trading account**.

**Strategy allocation**:
The capital budget for one **strategy** in a **trading account**, after its settled net results and any manual limit changes.

**Strategy position**:
The total shares of an instrument held by a **strategy** across its **run positions**.

**Run position**:
The shares of one instrument owned by a **strategy run**.

**Closed trade**:
All fills from a **strategy run**'s first purchase of a stock through the sale of its last share.

**Square-off close**:
A close of a selected **paper run** that cancels its outstanding orders and sells the shares it still holds.

**Soft close**:
A close of a selected **paper run** that cancels its outstanding orders and retains its **run positions** in the **paper account**.

**Blocked cash**:
Cash set aside from a **strategy allocation** for the expected cost and charges of the unfilled portion of an open buy order. That amount also counts toward the **trading account**'s total reservations.

**Available cash**:
Settled cash in the **trading account** less **blocked cash** across all its strategies.

**Broker buying credit**:
The eligible portion of pending sale proceeds a trader can spend before settlement. It becomes settled cash at settlement and can only be spent once.

**Available buying power**:
Settled cash plus **broker buying credit**, less the total reservations on open orders.

**Opening holding**:
Shares the trader records as already owned in the **holding account**. They count toward that account's sector exposure.

**Cash and carry**:
Zerodha's equity delivery product, also called CNC. The trader pays for purchases in full and can carry the shares overnight.

**Sector weight**:
The share of total portfolio value held in a given sector. A portfolio worth ₹10 lakh with ₹3 lakh in bank shares has a 30% weight in banks.

**Sector heatmap**:
The Insights view that uses tiles to show how NSE sectors moved over a selected period.

**Report brief**:
The trader's saved instructions for what future Insights reports should cover. The trader can revise the brief through conversation.

**Scenario loss**:
The estimated drop in portfolio value under a stated assumption about prices. One example is a 10% fall in bank shares while other holdings stay flat.
