# NautilusTrader replay probe

The headless probe exercises the native Rust strategy submission API on NautilusTrader `0.69.0`. The strategy submits orders from its completed-bar callback through `Strategy::submit_order`. Tests observe the strategy's public order events. The fixture uses external one-minute OHLCV bars dated at their close, a simulated NSE cash venue, zero fees, and zero slippage. Resting limits use post-only orders with the native fill-on-touch probability set to zero. A native buy seeds one share before each sell limit.

## Run the probe

Use Rust 1.100 or newer. The commands below were verified with 1.100.1 and cached dependencies. Run from the repository root.

```sh
cargo test --manifest-path backend/Cargo.toml --locked --offline
cargo test --manifest-path backend/Cargo.toml --locked --offline --test replay_adoption -- --ignored --test-threads=1
```

The first command runs fixture validation and checks the observed native behavior. The second checks the five failing product criteria and prints the order traces. Remove `--offline` if dependencies need to be downloaded.

## Observed results

Both buy and sell limits stayed open on a touch and filled at ₹100 after a strict crossing. The synthetic Infosys session fixture contains 362 of 375 scheduled candles. It has 13 absent minutes from 15:16 through 15:28 IST and resumes at 15:29. The prices and volumes are generated.

Each recorded fill below was for one share with ₹0.00 commission. Times are event timestamps in nanoseconds since the Unix epoch. In the first case, the signal close and scheduled next open share a time boundary. The fill price and its callback sequence distinguish the two.

| Criterion | Expected | Native strategy trace |
|---|---|---|
| Close crossover with a next candle | Buy at the next open of ₹103 at `1795751220000000000`. | The decision sees ₹99 then ₹100. Initialized → Submitted → Filled at `1795751220000000000` for ₹100, followed by the next bar callback at `1795751280000000000`. |
| Crossover on the final candle | Record the ₹100 signal and leave it unfilled. | The strategy records the ₹100 signal at `1795751220000000000`. Initialized → Submitted → Filled at that same time for ₹100. |
| Market order due at the first missing open | Expire at 15:16 IST, `1795772760000000000`. | The decision sees the 15:15 candle close at ₹1,500.10. Initialized → Submitted → Filled at `1795772760000000000` for ₹1,500.10. |
| Resting ₹100 buy with next open ₹98 | Fill at ₹98 at `1795751220000000000`. | Initialized → Submitted → Accepted at `1795751220000000000`. Filled at `1795751280000000000` for ₹100, before the bar callback. |
| Resting ₹100 sell with next open ₹102 | Fill at ₹102 at `1795751220000000000`. | Initialized → Submitted → Accepted at `1795751220000000000`. Filled at `1795751280000000000` for ₹100, before the bar callback. |

NautilusTrader remains a candidate. The probe covers native bar matching and synthetic gap coverage. The historical Infosys sample, five-consecutive-candle skipped evaluations, shared allocations and cash checks, hold decisions, partial fills and attribution, and cutoff and recovery remain open. See the [adoption test](../docs/TECHNICAL-SPEC.md#nautilustrader-adoption-test).
