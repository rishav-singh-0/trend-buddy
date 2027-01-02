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
The exact comparison uses the window already required by paper checkpoints.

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
