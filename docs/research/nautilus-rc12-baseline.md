# NautilusTrader rc12 baseline

Compared with commit `4f13df2`, [v2.0.0rc12](https://github.com/nautechsystems/nautilus_trader/blob/v2.0.0rc12/Cargo.toml)
requires no trading code or saved-result migration for the cases tested.
All seven direct dependencies are pinned to 0.71.0. The locked workspace
tree contains 13 distinct Nautilus crates, all at 0.71.0. The package and
workspace now require Rust 1.100.1, matching the Linux builder.

## Verification

Counts are **passed / failed / ignored** per invocation group. Rows overlap:
the audit is a subset of the workspace, and the last two suites explicitly
run tests ignored by default.

| Check | 0.69.0 | 0.71.0 |
| --- | --- | --- |
| Locked local backend build (macOS) | Passed | Passed |
| Locked release build (Linux image) | Not rerun | Passed |
| Adoption, replay, matcher, paper, signal-bar and strategy audit | 54 / 0 / 6 | 54 / 0 / 6 |
| Default workspace suite | Not run in full | 98 / 0 / 22 |
| Disposable TimescaleDB | 2 / 0 / 0 (paper and SMA only) | 17 / 0 / 0 (all, including both originals) |
| Native adoption probes, run individually | 0 / 5 / 0 | 0 / 5 / 0 |

For the compatibility check, the old binary saved an SMA (1/2) backtest
using 375 synthetic TITAN minute candles for 2025-12-26. After switching
binaries against the same disposable database, the new server returned
the identical saved result, including both fills, activity and 100 paise P&L.

## First differing fill in each native probe

Each cell shows Unix nanoseconds and INR price for one share with zero
commission. “None” means no fill. The expected trace is the same on both
releases. These are native engine comparisons, not the production fill path.

| Scenario | Expected | 0.69.0 actual | 0.71.0 actual |
| --- | --- | --- | --- |
| Market order from close | 1795751220000000000 @ 103.00 | 1795751220000000000 @ 100.00 | 1795751220000000000 @ 100.00 |
| Final candle signal | None | 1795751220000000000 @ 100.00 | 1795751220000000000 @ 100.00 |
| Missing due open | None | 1795772760000000000 @ 1500.10 | 1795772760000000000 @ 1500.10 |
| Resting buy | 1795751220000000000 @ 98.00 | 1795751280000000000 @ 100.00 | 1795751280000000000 @ 100.00 |
| Resting sell | 1795751220000000000 @ 102.00 | 1795751280000000000 @ 100.00 | 1795751280000000000 @ 100.00 |

The full probe traces matched across releases. Both recorded the expected
signal at 1795751220000000000 (1795772760000000000 for the missing open).

- Market orders: signal → Initialized → Submitted → Filled, all at signal
  time. The first case requires the next opening price, not the signal close.
  The final candle requires a visible signal without a fill. The missing
  open requires Expired at 1795772760000000000; neither release emitted it.
- Resting buy and sell: signal → Initialized → Submitted → Accepted at
  signal time, then Filled one minute later. Both require acceptance and
  a fill at the better opening price at the same timestamp as the signal.

The upgrade alone does not deliver next-open execution or resting price
improvement. Keep the existing execution path and broker submission disabled.

## Recheck

From the backend directory with Rust 1.100.1 selected, run the database
command only with DATABASE_URL pointing at a disposable TimescaleDB.

```sh
cargo tree --locked --workspace --prefix none | grep '^nautilus-' | cut -d' ' -f1,2 | sort -u
cargo build --locked --workspace --bins
cargo test --locked --workspace
cargo test --locked --bin trend-buddy -- --ignored --test-threads=1
for probe in market_order_from_close_fills_at_next_open \
  final_candle_signal_remains_visible_and_unfilled \
  market_order_expires_when_due_open_is_missing \
  resting_buy_fills_at_better_open resting_sell_fills_at_better_open
do
  cargo test --locked --test backtest_adoption -- --ignored --exact "$probe"
done
```
