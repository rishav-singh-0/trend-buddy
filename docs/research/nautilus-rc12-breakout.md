# Opening Range Breakout: native cutover blocked on rc12

The historical report requires a completed five-minute window before a price exit.
A stop takes priority over the target and sells at the worse of the stop and the
window open. Both native bar orderings and an execution-quote experiment were
tested with NautilusTrader 0.71.0. Neither preserves the whole rule. Keep the
existing historical implementation; no production or broker path changed.

## First divergence after configuring the native venue

The [report fixture](../../backend/strategies/opening-range-breakout/tests/session.rs)
runs the historical entry point with 20 warm-up sessions, a 500.00 opening
price and a 498–502 range, then a close at 503 with 1.5 times normal volume.
The [native probe](../../backend/tests/backtest_adoption.rs) isolates execution
from that decision: cash account, 100,000 INR, no costs, a market buy of
19 with a 500 stop-market and 509 limit in a native bracket. Times are Unix
seconds; the first window after entry is 503/504/502/503, the next
498/515/495/503, each with 1,000 shares.

| Time | Required | Native execution quotes |
| --- | --- | --- |
| 1795751700 | Buy 19 at 503 | Same |
| 1795752000 | Wait for completed bar | **Both exit orders canceled** on the 498 open |
| 1795752300 | Sell 19 at 498 | No sale |
| End | 9,990,500 paise, flat, one closed trade | 9,044,300 paise, 19 open, no closed trade |

The opening quote triggers a stop before this window has completed. Providing
liquidity now would fill too early. Withholding it via the native FillModel
returns an empty book, but does not defer that market order. The bracket is
gone by the close. The probe checks cancellations, account cash and open
positions directly. It does not manufacture fills or adjust their timestamps.

## Other configurations tested

- With OHLC 503/510/495/503 the default and adaptive bar execution both
  sell at 509 instead of 500: the high is closer to the open.
- Sending low then high at completion with bar execution off sells at the
  low (495) without a stop-specific book. Providing depth at the stop,
  bounded by the completed window's open, fixes that case. Withholding
  depth on the opening gap also lets a 510 open followed by a stop sell
  at 500 at completion. It does not fix the 498 stop gap above.
- The historical tests separately preserve the two filter scenarios, stock
  order, tied candidates, missing minute, missed entry, adverse costs,
  target touch versus trade-through, insufficient volume and outstanding
  exposure without flatten liquidity. These are not claims of native parity.

From the backend directory, run:

```sh
cargo +1.100.1 test --offline -p opening-range-breakout
cargo +1.100.1 test --offline --test backtest_adoption breakout
cargo +1.100.1 test --offline --test backtest_adoption breakout_stop_gap_parity -- --ignored
```

The last command exercises the unresolved requirement and **fails** on rc12.
