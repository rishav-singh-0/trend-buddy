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
The paper worker publishes each completed external minute close once per
feed frame. Each deployment consumes it only after its own IOC settles. The price-only bar is never matching liquidity.
A cold recorded deployment replays at most one lookback of committed inputs
without dispatching orders. Resume requires the pinned build, tape, decision
timestamps, close prices and settled holdings to agree. Old JSON remains
readable, but a legacy indicator checkpoint alone cannot authorize resume.
An incoming feed has no pinned history: explicit review and a new consecutive
lookback are required after interruption. No broker orders are submitted.

### Shared paper delivery

The recorded worker selects runs pinned to the current tape. Each incoming
worker selects only its provider's keys. Before processing a frame, the
trader subscribes running SMA instances and removes paused or retired ones.
The first eligible decision publishes the instrument's bar. Each native
callback stages one bar without advancing the indicator. Freshness checks
still run independently; a skipped deployment cannot advance from a
neighbor's observation. Recovery seeds only that deployment's indicators,
without republishing private history.

In account order, each deployment settles its IOC, consumes its staged
bar against the settled shares, then reserves any next order. An earlier
buy cannot spend cash from a later sale. No matching or reservation moved
out of the account loop.

The shared-close fixture feeds 100, 90, 110 paise to two 1/2-period runs.
Previously, the second run could accept 80 instead of the published 110.
It now rejects that conflict without consuming the close. At 110 the flat
run buys and the newly invested run holds. A paused run cannot consume
the next close and warms up again after a gap. The BEL replay above also
uses shared delivery, including its cold restart.
