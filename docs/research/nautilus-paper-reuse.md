# Paper execution: what NautilusTrader can own

**Recommendation:** Keep the current native matcher and PostgreSQL ledger. Compare a longer-lived sandbox against recorded runs before moving order state into it. Sources below are the Rust crates at the [backend pin](../../backend/Cargo.toml), 0.69.0, not nightly documentation.

## Execution

[The matcher](../../backend/src/paper_matcher.rs) already submits a native market IOC against a supplied L1 quote. It uses an isolated thread, a synthetic equity, an empty account cache and margin mode for matching only. With no displayed size it cancels locally; otherwise it checks native fills against the executable side and remaining size. [StoredRun::execute](../../backend/src/paper_runs.rs) decides when to dispatch: it waits for ask activation, cancels on a failed limit or reserved-price check, and consumes shared size. A pending instruction is **not** necessarily an order at the simulated venue.

[SandboxExecutionClient](https://docs.rs/crate/nautilus-sandbox/0.69.0/source/src/execution.rs) supports per-instrument matching engines, quote processing, submission, modification and cancellation. A persistent client could avoid per-command creation. Use distinct instrument and order IDs and feed each eligible quote once. Do not assume a resting native stop or limit reproduces the app's first eligible quote rule.

**Gate:** Replay identical inputs through both paths. Compare order sequence, trigger time, fill price in paise, partial fill and canceled quantity, including two runs competing for one bid, exhausted size, a gap through a limit, and unrelated instruments. Start with [recorded execution and shared-bid tests](../../backend/src/paper_runs.rs) and [live session filtering](../../backend/src/paper_runs/live.rs).

## Risk

[RiskEngine](https://docs.rs/crate/nautilus-risk/0.69.0/source/src/engine/mod.rs) checks price and quantity, supports halted and reducing states, and records account reservations until the account reflects dispatched orders. That is a different interval from the application's pre-dispatch cash hold. [AccountState::spendable](../../backend/src/paper_runs.rs) caps shared cash by strategy-and-instrument allocation less cost and blocked funds plus realized P&L.

**Gate:** Compare native decisions in shadow mode with populated cash accounts, positions and real instrument constraints. Test simultaneous buys, a pending reservation across pause, cancellation release, realized losses, and two runs selling the same instrument without selling each other's shares. Keep allocation and ownership checks; never debit the same hold twice.

## Persistence and restart

[ExecutionEngine::load_cache](https://docs.rs/crate/nautilus-execution/0.69.0/source/src/engine/mod.rs) reloads the cache and rebuilds indexes. [Sandbox startup](https://docs.rs/crate/nautilus-sandbox/0.69.0/source/src/execution.rs) loads cached open orders; restored stops wait for live book data. Neither operation reconstructs Trend Buddy's review decision. [The paper worker](../../backend/src/paper_runs.rs) locks the account row, reads runs in ID order and saves run and playback state transactionally. On startup it checks pinned builds and recordings, interrupts previously available active feeds and flags pending gaps for review.

**Gate:** Kill and restart before and after commit, including a pending trigger and partial IOC. Verify cursor, reservations, inventory, fills and review state together. No duplicate execution, inferred fill from a missing quote or automatic resume. If a persistent sandbox advances before a failed SQL commit, discard and rebuild it from committed evidence before processing another quote. Treat native cache state as derived until those tests pass.
