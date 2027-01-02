# SMA replay on NautilusTrader 0.71.0

The native strategy owns one pair of SimpleMovingAverage indicators per
instrument. The bar callback advances them only at complete signal closes.
A missing signal bar discards the old pair. Pre-range closes seed the pair
without emitting events. The stock pool shares the account, not the indicators.

## Precision

For periods 1 and 2, feed 101, 100, 100 paise. With rupee inputs the first
difference is at close three: the slow indicator returns 0.9999999999999999,
so the fast value of 1.0 would trigger a false buy. Feeding integer paise
via update_raw gives equality. A fourth close of 101 buys, even though the
display rounds both averages to 101.

Below 2^35 paise, a 375-close sum is exact in binary64 and two unequal
averages differ by at least 1/375² paise, more than one unit of precision.
For larger inputs preserve the exact comparison until the next reset:
eleven equal closes of 10^15 paise then one paise higher should buy at
periods 10 and 11. Both native values round to the same binary64 value.
The exact comparison uses a bounded in-memory window; it is not a persisted indicator checkpoint.

## Timing and results

All five [baseline probes](nautilus-rc12-baseline.md) still fail on direct
bar execution. At the signal timestamp a market order fills at ₹100 instead
of ₹103, including an unwanted ₹100 fill on the final bar. A missing open
still produces a ₹1500.10 fill. Both resting limits fill at ₹100 a minute
late instead of ₹98 and ₹102. Keep the eligible-open quote and cutoff
policy; the native exchange still matches the submitted orders.

The 16 non-ignored adoption fixtures, 21 replay tests, paper SMA test,
two indicator fixtures and disposable TimescaleDB launch/rerun test passed.
The saved event page includes the warm-up count, baseline and ordinary
holds, and missing-minute explanation.

## Paper parity

The recorded BEL fixture feeds both native callbacks nine minute closes at
₹100, 100, 100, 100, 90, 120, 120, 80, 80, starting flat. Slow periods
three and five (fast two) establish different baselines. Both buy at close
six and sell at close eight. The fixture compares each timestamp, warm-up
count, hold explanation, metrics and side. Only the one-share deployment
compares fill prices and size against historical execution. The other
deployment consumes ten remaining shares at each later eligible quote.

One trader per feed keeps the native strategy registry on its owning thread.
The paper worker publishes completed external minute closes only after the
deployment's IOC settles. The price-only bar is never matching liquidity.
A cold recorded deployment replays at most one lookback of committed inputs
without dispatching orders. Resume requires the pinned build, tape, decision
timestamps, close prices and settled holdings to agree. Old JSON remains
readable, but a legacy indicator checkpoint alone cannot authorize resume.
An incoming feed has no pinned history: explicit review and a new consecutive
lookback are required after interruption. No broker orders are submitted.

### Remaining limitation: shared paper delivery

In rc12, publishing an external bar on the instrument topic invokes every
subscribed instance. Paper currently arms only the run whose IOC just settled.
For N eligible runs on a symbol this means N publications and N² callbacks,
including callbacks that return without advancing an indicator.

A single broadcast before settlement gives the wrong holdings: on the BEL
fixture's sixth-to-seventh close transition, the second deployment has not
yet received its ten shares. Settling all IOCs before broadcasting also
changes ordering. For example, with no available cash, an earlier buy
must be rejected even if a later deployment sells at that quote. Moving
the sale ahead of the earlier reservation would fund that buy. Keep ordered
delivery until a grouped callback can preserve both the holdings at each
decision and the cash available at each reservation. The shared-stream
subscription probe alone does not demonstrate this property.

One option to test is to separate observing the close from applying the
position to the crossover. That requires registering and warming the exact
eligible subscribers before each broadcast (including live freshness and
pause checks), then consuming observations in account order after each IOC.
