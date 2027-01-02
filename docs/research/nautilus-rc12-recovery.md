# Recovery on NautilusTrader v2.0.0rc12 (Rust 0.71.0)

## Recorded paper and native acknowledgement evidence

From the backend with Rust 1.100.1, run `cargo test --offline --bin trend-buddy paper_runs -- --include-ignored` with a disposable TimescaleDB DATABASE_URL, and `cargo test --offline --test recovery_adoption`. All 14 paper tests and the offline venue probe passed.

- A deferred commit failure after matching leaves cursor 1, no fills and the original stop reservation. The retry commits eight shares at 150,050 paise, twelve canceled. With order 2 pending, two startup recoveries and a cold worker tick leave both IDs, all fills and the 3,040,000 paise hold unchanged. Canceling order 1 conflicts; canceling 2 releases only its hold. A soft close keeps eight shares across restart.
- First failures before the fix: a waiting feed remained eligible for polling instead of interrupted, and Resume returned 200 after changing the owned eight shares to nine. Startup now interrupts waiting feeds too. Reconciliation, resume, square-off and new runs check all runs' order identities, fills, holdings, cash and holds. A mismatch returns 409. No new storage or order writer.
- The recorded BEL test restarts the shared native trader after close five. Native callbacks warm from the verified window without dispatching past decisions. Missing events, legacy history without closes and a revised source hash fail verification. The next buy and later sale match uninterrupted history. A missing deployment plan pauses only that run.
- The [mock acknowledgement probe](../../backend/tests/recovery_adoption.rs) restores initialized/submitted native events with OrderAny::from_events. The same accepted venue snapshot twice, with another replay between, leaves one original submission, one acceptance and zero fills. This exercises native reconciliation, not a broker connection.

## Remaining boundary

The incoming paper feed is not a revision-pinned historical service. At the first restart with an incoming SMA window, the existing interruption path clears those closes. The latest provider candle and fresh book cannot independently attest the prior window. Native event replay cannot recover market inputs that were never pinned. Keep automatic remote recovery blocked: the independent runner needs original-provider history and durable ordered events before it can demonstrate continuity offline. Incoming paper still requires explicit review and a fresh lookback. No backfilled fill, real submission, remote SQLite deployment or OS-level crash test is claimed.
