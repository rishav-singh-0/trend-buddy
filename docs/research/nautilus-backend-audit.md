# NautilusTrader reuse audit

Backend at `4f13df2` · [Rust dependencies](../../backend/Cargo.toml) pinned to 0.69.0 · [native-first decision](../adr/0012-native-nautilus-first.md)

**Start with Turn of the Month.** It is a single-instrument test of whether a native Rust strategy can replace a complete hand-written order and cash loop. The existing SMA path already demonstrates native matching. Do not start by replacing it, adding a generic strategy interface or removing the order-timing rules. No production deletion in this review was proven safe without a replacement.

## What can move, and what must stay

| Priority | Current implementation | Native replacement and deletion criterion |
|---|---|---|
| 1 · Replace | [Turn of the Month](../../backend/strategies/turn-of-the-month/src/historical_backtest.rs#L298) updates cash, units and fills alongside calendar selection and distributions. | Use [BacktestEngine strategy registration](https://docs.rs/crate/nautilus-backtest/0.69.0/source/src/engine.rs#625) and native order events. Retain publication-time calendar selection, sizing caps and entitlement/payment rules. Remove the manual execution loop only after the comparison below. |
| 2 · Replace | [Opening Range Breakout](../../backend/strategies/opening-range-breakout/src/historical_backtest.rs#L265) maintains holdings and produces its own fills. | Move orders, positions and fills to the same engine. Keep volume ranking and strategy logic. Require complete five-minute windows, no late entry, next-open sizing, stop-before-target on ambiguous bars, strict target trade-through and an unfilled exit when no eligible minute exists. The [existing test](../../backend/strategies/opening-range-breakout/src/historical_backtest.rs#L514) covers only part. Do not let default intrabar ordering choose a different result. |
| 3 · Narrow | [SMA execution](../../backend/src/backtests/native_replay.rs#L471) already registers a native strategy. The callback delegates to [CloseSignal](../../backend/strategies/core/src/scheduled_close.rs#L33); [paper](../../backend/src/paper_runs.rs#L1098) restores and serializes it on each close. | Move the rule into a native [Strategy](https://docs.rs/crate/nautilus-trading/0.69.0/source/src/strategy/mod.rs#109). Retire the custom callback and checkpoint path only after both callers migrate and restart tests pass. The [existing SMA](../../backend/strategies/sma-crossover/src/backtest.rs#L88) compares integers before rounding. Test ties, first complete baseline, gaps and warm-up before switching to a native indicator. The indicator crate is not in the current lockfile. |
| 4 · Reuse | [Paper IOC](../../backend/src/paper_matcher.rs#L103) creates a thread and native sandbox per nonempty match. | Evaluate a long-lived sandbox per account, not per strategy. Do not remove the displayed-size check or release a reservation twice. [Detailed paper, risk and restart findings](nautilus-paper-reuse.md). |
| 5 · Narrow | [Historical signal windows](../../backend/src/backtests/signal_bars.rs#L14) enforce session alignment and complete inputs. [KiteBars](../../backend/src/paper_runs/live.rs#L340) fetches a provider-published previous close; it is not a tick aggregator. | Use [native aggregation](https://docs.rs/crate/nautilus-data/0.69.0/source/src/engine/bar.rs) where inputs match. Keep exchange calendars, provider eligibility, snapshot pins and explicit missing-minute checks. Compare partial sessions, split sessions, full weeks and late publication. No verified drop-in provider replacement was established. |
| 6 · Compare | [Report](../../backend/strategies/core/src/replay/report.rs#L30) computes marked equity, benchmark and filtered win rates. [Tariffs](../../backend/src/backtests/native_costs.rs#L71) reconcile charges in paise. | Compare [native drawdown](https://docs.rs/crate/nautilus-analysis/0.69.0/source/src/statistics/max_drawdown.rs#67) on the same marked equity returns and [win rate](https://docs.rs/crate/nautilus-analysis/0.69.0/source/src/statistics/win_rate.rs#62) on the same realized P&L cohort. Match sign, units, cutoff exits and unavailable metrics. Keep benchmark construction and verify same-day reclassification, rounding and depository fees before retiring any cost logic. |

**Do not delete by name.** [Native replay](../../backend/src/backtests/native_replay.rs#L303) runs current batch backtests, not the removed interactive feature. [Backtest dispatch](../../backend/src/backtests/mod.rs#L103) still serves two execution paths. Retire the historical simulation branch only after both observation-backed strategies move; keep observation validation. The [research evaluator](../../backend/src/strategies/mod.rs#L62) is a separate caller, not a live deployment process. Preserve workspace authentication protections, broker authorization, durable order attribution, provider integration, and immutable saved inputs. This audit does not establish production live-broker readiness.

## First comparison: Turn of the Month

1. Keep the current simulator as a test oracle. Feed both paths identical pinned candles, calendar vintages, distributions, settings, costs and starting cash. Include the existing [missing-exit fixture](../../backend/strategies/turn-of-the-month/src/historical_backtest.rs#L518) and a distribution whose payment date coincides with an entry.
2. Compare the ordered decisions, order and fill timestamps, price in paise, quantity, fees, units, receivables, cash and marked equity **at every event**, not just final return. Payment-day proceeds cannot fund that morning’s order. Missing exit liquidity must defer the exit. A corrected calendar cannot change a saved run.
3. Require the same saved result and benchmark semantics. If a difference remains, record the first divergent event before changing any policy. When equal, remove the manual execution path, retain the expected traces as tests, and then evaluate Breakout. No permanent dual execution in production.

## Evidence from local tests

Run from [backend](../../backend) with installed Rust 1.100.1. No broker or network access required. The default compiler was older than the pinned dependencies require.

| Command after `cargo +1.100.1 test --locked --offline` | Observed |
|---|---|
| `--test backtest_adoption` | 16 passed; 5 ignored by design |
| `--test backtest_adoption -- --ignored` | All 5 baseline probes failed as documented |
| `--bin trend-buddy -- native_replay::tests paper_matcher::tests` | 24 passed |
| `--bin trend-buddy -- paper_runs:: backtests::signal_bars::` | 11 passed; 1 TimescaleDB integration test ignored |
| `-p opening-range-breakout -p turn-of-the-month --lib` | 3 passed |

The five probes test the **unadapted native bar path**, not the production adapter. Three concern close-time execution (next open, final candle, missing next open); two concern better opening prices on resting buy/sell limits. In the sell probe the result was ₹100 rather than the expected ₹102. The [enabled scheduling and quote tests](../../backend/tests/backtest_adoption.rs#L40) show why the existing timing logic earns its place. These tests characterize current behavior; they do not prove either proposed migration.
