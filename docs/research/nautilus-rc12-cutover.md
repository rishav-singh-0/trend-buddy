# Native execution: verification and remaining gates

**Local simulation only.** The Mac workspace uses PostgreSQL. Neither the
Linux workspace image nor the mock acknowledgement test is a remote live
runner. No broker submission was enabled or attempted.

## Rehearsal

Compared the [baseline](nautilus-rc12-baseline.md) with integration build
`763ab65` (Rust 1.100.1; 14 Nautilus crates, all 0.71.0). On macOS the
locked workspace passed 132 tests; 17 database tests passed separately on
disposable TimescaleDB 2.32.3 / PostgreSQL 17. The other five ignored probes
were run individually. All five still failed at the same timestamps and
prices as the baseline. Keep scheduled execution quotes; do not use direct
bar matching for next-open or improved-limit orders.

The Linux workspace image built successfully. Twelve frontend unit tests and
11 Playwright flows passed using the mock stack: single and pooled SMA via
stocks and baskets, gaps, no trades, edited presets, ETF rerun, pre-open
deployment, partial-fill soft close and full square-off after feed interruption.
The no-trade check opened the execution totals and verified two unavailable
win rates. No connected provider test ran.

Review regression tests cover an underfunded reservation before allocation
changes, a deleted decision and its missing close, and a staggered exit
against the same incoming snapshot. The second exit could previously use
five shares instead of the remaining two. Committed fills now reduce that
snapshot before the next poll.

### Restore and rollback

1. The pre-upgrade binary saved TITAN, 375 one-minute candles on 2025-12-26,
   periods 1/2, 100,000 paise, no costs. Backtest 1 recorded build
   `db472072a207a867ceb2407d1b195f8fe38bc58a025d95b93e123767f768b694`.
2. Restored a full custom-format pg_dump into a separate empty database using
   the TimescaleDB pre/post-restore hooks. The candidate reopened identical
   results, two fills, activity and 100 paise profit. It refused the missing
   build on rerun. The old binary then read the same records. In another
   database the old binary also opened a result newly written by the candidate.
3. Stopped the old server after order 1 of recorded paper run 1 on
   `synthetic-infosys-quotes-v1` filled eight of twenty shares. Both candidate
   and old binary reopened it paused with the same orders, holdings, deployment,
   allocation, reserved cash and realized cash movements. This tests inspection,
   not permission to resume an incompatible build.

Use an isolated restored database for rollback checks. Stop the current worker
before starting the previous binary. Inspect committed orders and holds first;
never redispatch an order to test recovery.

### Resource samples

The four-consumer [subscription fixture](nautilus-streams.md) took 0.01 s
wall time with 30,932,992 bytes peak RSS and zero block output operations
(macOS /usr/bin/time -l, debug test binary). It created no files. This is
an in-memory sample, not a durable runner disk-growth estimate. See the
[1,000-order comparison](nautilus-rc12-paper-matching.md) for the measured
speed/memory tradeoff before adding cash risk.

## Ownership and limits

| Owner | Verified path | Retained requirement |
| --- | --- | --- |
| Historical strategies | [SMA](nautilus-sma-rc12.md), [breakout](nautilus-rc12-breakout.md), [ETF](../../backend/strategies/turn-of-the-month/src/frozen.rs) | Exchange coverage, decision timing, distributions, volume and ambiguous-window policy. The native venue owns fills and accounts. |
| Data preparation | [Validated minute subscriptions](nautilus-streams.md) | Keep provider checks and complete windows. Internal composites accepted a missing minute and published an incorrect late close. |
| Paper account | [Sandbox](nautilus-rc12-paper-matching.md) and native cash risk | Preserve run ownership, strategy limits, durable reservations and quote evidence. A native cash account alone cannot authorize one strategy to sell another's shares. |
| Reporting | [Native statistics](nautilus-rc12-reports.md) | Retain benchmark construction and cohort attribution. Compare drawdowns within 1e-10 percentage points on fixtures, cash and counts exactly. |
| Cost ledger | [Native commissions](nautilus-rc12-fees.md) | Shared cross-strategy tariff allocation and dated settlement remain unverified. Paper still excludes fees. |
| Remote runner | [Recorded recovery and mock acknowledgement](nautilus-rc12-recovery.md) | No independent revision-pinned provider reread or remote SQLite restart proof. Do not automatically resume from an unverified incoming window. |

**Cutover remains blocked** for shared costed accounts and autonomous remote
recovery. Paper also retains [ordered per-run SMA publication](nautilus-sma-rc12.md#remaining-limitation-shared-paper-delivery).
Each eligible deployment updates its indicator once, but a shared symbol
still incurs redundant callbacks. Batching all fills before evaluating
signals would alter buying power. The local results do not certify
real-money operation.
