# Recovery on NautilusTrader v2.0.0rc12 (Rust 0.71.0)

## Recorded paper and native acknowledgement evidence

From the backend with Rust 1.100.1, run `cargo test --offline --bin trend-buddy paper_runs -- --include-ignored` with a disposable TimescaleDB DATABASE_URL, and `cargo test --offline --test recovery_adoption`. All 14 paper tests and the offline venue probe passed.

- A deferred commit failure after matching leaves cursor 1, no fills and the original stop reservation. The retry commits eight shares at 150,050 paise, twelve canceled. With order 2 pending, two startup recoveries and a cold worker tick leave both IDs, all fills and the 3,040,000 paise hold unchanged. Canceling order 1 conflicts; canceling 2 releases only its hold. A soft close keeps eight shares across restart.
- First failures before the fix: a waiting feed remained eligible for polling instead of interrupted, and Resume returned 200 after changing the owned eight shares to nine. Startup now interrupts waiting feeds too. Reconciliation, resume, square-off and new runs check all runs' order identities, fills, holdings, cash and holds. A mismatch returns 409. No new storage or order writer.
- The recorded BEL test restarts the shared native trader after close five. Native callbacks warm from the verified window without dispatching past decisions. Missing events, legacy history without closes and a revised source hash fail verification. The next buy and later sale match uninterrupted history. A missing deployment plan pauses only that run.
- The [mock acknowledgement probe](../../backend/tests/recovery_adoption.rs) restores initialized/submitted native events with OrderAny::from_events. The same accepted venue snapshot twice, with another replay between, leaves one original submission, one acceptance and zero fills. This exercises native reconciliation, not a broker connection.

## Simulated offline restart

From the backend, run `cargo +1.100.1 test --offline --test recovery_adoption -- --nocapture`. All three tests passed. The [restart fixture](../../backend/tests/recovery_adoption.rs) needs neither a workspace service nor a database server. SQLite is a dev-only feature. The fixture commits one row with a provider revision, SHA-256 of the ordered minute/close pairs, native order events, owned shares and outstanding buy quantity. It stores no candles or indicator state. The fill price is part of the execution record.

The control warms the shared SMA crossover (1, 2) on BEL.SIM closes 10,000, 9,000 and 11,000 paise. The buy receives a simulated fill of three of eight shares. After closing SQLite, the control evaluates minute four. A fresh instance reopens the file read-only, requests mock revision r7 again, verifies the window, suppresses historical decisions and restores the order with `OrderAny::from_events`. It checks account, strategy, instrument, original IDs, owned and remaining quantities against the simulated deployment and venue. The next close of 9,000 paise produces the same **sell signal**, fast 9,000 and slow 10,000, with three owned and five still outstanding. This is not permission to submit a sell.

Before validation, even deleting the middle close returned the same sell. The negative test now requires explicit pause reasons for a missing minute, a one-paisa correction under the original revision, a substituted revision, a stale or skipped feed minute and an extra share at the venue.

One macOS debug run of the isolated positive test under `env -i /usr/bin/time -l` measured 647 µs from reopen through decision, 8,192 bytes on disk and 20,512,768 bytes maximum RSS for the whole test process. This tiny in-memory provider has no network latency. These are not Linux runner sizing figures.

## Remaining boundary

The test drops and reconstructs state in one process with a fixed deployment and a single order after warm-up. It does not certify OS crash recovery, live provider fidelity, real-time feed latency, cash reservations or production runner deployment. Incoming paper still lacks revision-pinned history and requires explicit review and a fresh lookback. No execution client, broker submission or automatic production resume was added.
