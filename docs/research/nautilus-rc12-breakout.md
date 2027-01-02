# Opening Range Breakout on NautilusTrader 0.71.0

The [historical report](../../backend/strategies/opening-range-breakout/src/historical_backtest.rs)
uses a separate native cash venue for each filter scenario. The
[execution path](../../backend/strategies/opening-range-breakout/src/native.rs)
submits a native market-entry bracket, reads fills and commissions from order
events, and reports the cash balance and positions from the native cache.

## Why the quote schedule matters

An opening range of 498–502 and entry at 503 produce a 500 stop and 509
target. Both default and adaptive execution on a 503/510/495/503 bar sold at
509 instead of 500. Low-first quotes at the five-minute close fixed priority
but initially sold at 495. The venue's FillModel supplies depth at the worse
of stop and open, with adverse slippage. A limit requires strict trade-through
and enough volume for all shares.

Publishing each new open also broke stop gaps. With a 498 open at Unix
1795752000, denying liquidity until the completed window canceled both native
exits. The fix is to publish an opening quote only for a scheduled entry
or flatten. A resting bracket first sees the window at its close, so the
19 shares sell at 498 at 1795752300, leaving 9,990,500 paise and no exposure.

## Comparison

Compared the full result and event JSON against the previous implementation
offline for 60 generated four-stock sessions (375 minutes each) plus the
original six report cases. All matched exactly. The temporary oracle was
removed. The [retained fixtures](../../backend/strategies/opening-range-breakout/tests/session.rs)
cover both filters, ordered and tied candidates, missing observations, thin
entries, stops and flattening, strict limits, gap prices, charges, timestamps
and residual exposure. Run from the backend directory:

```sh
cargo +1.100.1 test --offline -p opening-range-breakout
```
