# Trend Buddy

A trader chooses which strategies to run and tracks the resulting orders and portfolio exposure.

## Language

**Strategy**

The rules a trader writes to decide when to trade. A strategy can use prices, news or other events as inputs.

**Stock pool**

The stocks the trader makes available to a replay. A **strategy** can choose different stocks from that pool as the run progresses.

**Strategy version**

A particular revision of a **strategy**. It identifies the rules, inputs and parameters used for a given run.

**Strategy run**

One execution of a **strategy version**. A trader can pause and resume the same run. Starting the version again as a new run creates a separate history and performance record.

**Strategy decision**

The outcome of a rule evaluation in a **strategy run**, including the reason and the input values the rule used. Holding is a decision even when the strategy places no order.

**Paper account**

An account with simulated cash and holdings. Trend Buddy uses market data and the run's fill assumptions to decide whether an order fills and updates the paper account when it does.

**Holding account**

The account where the trader records investments held outside active strategies. Its cash and shares are unavailable to strategies.

**Trading account**

The account that holds cash and records each **strategy**'s positions until sale. In the first release it is a **paper account** with its own **trading quota**.

**Trading quota**

The starting cash the trader allocates to the **trading account**. The account can reuse settled gains.

**Strategy allocation**

The capital budget for one **strategy** in the **trading account**. The trader sets the starting amount and can change the limit, which rises or falls with that strategy's settled trading results after charges.

**Strategy position**

The total shares of an instrument held by a **strategy** across its runs. Each **strategy run** can sell only the shares it bought and still holds.

**Closed trade**

All fills from a **strategy run**'s first purchase of a stock until that run sells its last share. A later purchase starts another trade.

**Square-off close**

A stop that cancels the **strategy**'s outstanding orders and sells its remaining shares.

**Soft close**

A stop that cancels the **strategy**'s outstanding orders and leaves its shares in the **trading account** under that strategy's name. The trader can later choose a **square-off close** to sell them.

**Blocked cash**

Cash set aside from a **strategy allocation** for the expected cost and charges of the unfilled portion of an open buy order. That amount also counts toward the **trading account**'s total reservations.

**Available cash**

Settled cash in the **trading account** less **blocked cash** across all its strategies.

**Opening holding**

Shares the trader records as already owned in the **holding account**. They count toward that account's sector exposure.

**Cash and carry**

Zerodha's equity delivery product, also called CNC. The trader pays for purchases in full and can carry the shares overnight.

**Sector weight**

The share of total portfolio value held in a given sector. A portfolio worth ₹10 lakh with ₹3 lakh in bank shares has a 30% weight in banks.

**Scenario loss**

The estimated drop in portfolio value under a stated assumption about prices. One example is a 10% fall in bank shares while other holdings stay flat.
