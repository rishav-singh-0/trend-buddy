# Shared close subscriptions on NautilusTrader v2.0.0rc12 (Rust 0.71.0)

**Use native external minute subscriptions for close signals. Do not replace
provider publication or coverage checks with native internal time bars.**
The [offline probe](../../backend/tests/native_backtest/streams.rs) uses the
same [scheduled close validation](../../backend/src/backtests/signal_bars.rs)
as historical replay. It does not build synthetic five-minute OHLC or run
a second aggregator.

Run from the backend: `cargo +1.100.1 test --offline --test backtest_adoption --bin trend-buddy streams`.
Two tests characterize discrepancies, not successful composite parity.

On 27 Nov 2026 the synthetic INFY.NSE windows are 09:15–09:35 and
09:37–09:44 IST. One strategy sees 26 published minutes. Three five-minute
consumers share that input. Two see 09:20, 09:25, 09:30 and 09:42
(₹105, ₹110, ₹115, ₹127); the third unsubscribes at 09:21 and reconnects
at 09:26, missing only 09:25. All three resubscribe for the second session.
The 09:30 event arrives at 09:30:02. A stale quote does not replace the
missing 09:32 minute. No shortened final candle or truncated week counts.
The fixture checks event and publication times separately.

## First differences with internal five-minute LAST from external minutes

- With sequence validation enabled, empty bars disabled and close timestamps,
  the first incorrect close is **09:30 ₹114**, before the final minute is
  published. Also, 09:35 emits ₹120 despite the missing input.
- A 2,000,000 µs build delay gets ₹115 but moves the **first** on-time
  09:20 event to 09:20:02. Skipping the first non-full bar with this delay
  loses the first close of each window. A fixed delay cannot represent
  variable publication times without changing the event trace.
- Resubscribing with a two-minute origin offset aligns the second window
  to 09:42 instead of 09:40. Alignment does not solve either discrepancy.

Keep the [incoming feed](../../backend/src/paper_runs/live.rs) partitioned
by provider before publishing: instrument and bar type alone do not identify
the provider. Retain historical pins, calendar windows, previous-minute
provider requests and quote freshness checks. The frozen coverage set is
for pinned historical data only; paper must wait for the published close.
This is a native strategy subscription reconnect test, not a broker network
reconnect or live submission test.
