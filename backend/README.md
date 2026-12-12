# NautilusTrader replay probe

The headless probe exercises the native Rust strategy submission API on NautilusTrader `0.69.0`. The tests submit through `Strategy::submit_order` and observe public order events from a simulated NSE cash venue with zero fees and slippage. The raw OHLC baseline uses external one-minute bars dated at their close and post-only limits with the native fill-on-touch probability set to zero. A native buy seeds one share before each sell limit.

## Run the probe

Use Rust 1.100 or newer. The commands below were verified with 1.100.1 and cached dependencies. Run from the repository root.

```sh
cargo test --manifest-path backend/Cargo.toml --locked --offline
cargo test --manifest-path backend/Cargo.toml --locked --offline --test replay_adoption -- --ignored --test-threads=1
```

The first command runs the candidate execution tests and the raw OHLC observations. The second intentionally fails the five raw OHLC product criteria and prints their order traces. Remove `--offline` if dependencies need to be downloaded.

## Candidate execution through synthetic quotes

The candidate disables venue matching on strategy bars and feeds it synthetic quotes generated from each observed candle. At a shared timestamp the engine processes the prior candle's close quote and completed bar, then the next candle's opening quote. The strategy records its close decision and submits a due market order when the opening quote is available. A public `FillModel` supplies simulated liquidity for resting limits. Prices and sizes on this feed are simulation assumptions. The low and high quotes use a fixed low-first order immediately before each close, and their timestamps do not represent observed intraminute prices. The resting-limit cases cover single-share orders, zero slippage and enough simulated liquidity to fill in full.

| Fixture | Observation |
|---|---|
| Close crossover, next open, and final candle | The ₹100 crossover fills at the observed next candle's ₹103 open through the native strategy API. At the replay cutoff the crossover still produces a decision, and its intent remains unsubmitted. |
| Resting limit | Buy and sell limits at ₹100 stay open on touch, fill at ₹100 on a strict intrabar crossing, and improve to ₹98 for a better buy open or ₹102 for a better sell open. |
| Missing open and five-candle rule | The synthetic Infosys session contains 362 of 375 scheduled candles. The market intent expires before native submission at the missing 15:16 IST open. The five-consecutive-candle rule logs skips for the 13 missing closes and for the first observed candle after the gap. A second fixture verifies that evaluation resumes on the fifth consecutive candle. |
| Hold | The one- and two-candle averages are ₹99 and ₹100. The public strategy callback records both values and the hold reason, and the order history stays empty. |
| Step and run | Streaming one completed candle at a time produces the same recorded decisions, skipped evaluations and native execution sequence as a continuous run on the tested fixtures. Each step includes all data at its last timestamp, including the next open when it shares the close timestamp. |

The probe shows that these execution rules can use the public NautilusTrader API without replacing its matching loop. NautilusTrader remains a candidate. The historical Infosys session, allocation and attribution checks, cash and charge policies, partial-fill reservations, cutoff liquidation and cancellation, and recovery of a persisted run remain open. See the [adoption test](../docs/TECHNICAL-SPEC.md#nautilustrader-adoption-test).

## Raw OHLC baseline

Both buy and sell limits stayed open on a touch and filled at ₹100 after a strict crossing. The synthetic Infosys session fixture contains 362 of 375 scheduled candles. It has 13 absent minutes from 15:16 through 15:28 IST and resumes at 15:29. The prices and volumes are generated.

Each recorded fill below was for one share with ₹0.00 commission. Times are event timestamps in nanoseconds since the Unix epoch. In the first case, the signal close and scheduled next open share a time boundary. The fill price and its callback sequence distinguish the two.

| Criterion | Expected | Native strategy trace |
|---|---|---|
| Close crossover with a next candle | Buy at the next open of ₹103 at `1795751220000000000`. | The decision sees ₹99 then ₹100. Initialized → Submitted → Filled at `1795751220000000000` for ₹100, followed by the next bar callback at `1795751280000000000`. |
| Crossover on the final candle | Record the ₹100 signal and leave it unfilled. | The strategy records the ₹100 signal at `1795751220000000000`. Initialized → Submitted → Filled at that same time for ₹100. |
| Market order due at the first missing open | Expire at 15:16 IST, `1795772760000000000`. | The decision sees the 15:15 candle close at ₹1,500.10. Initialized → Submitted → Filled at `1795772760000000000` for ₹1,500.10. |
| Resting ₹100 buy with next open ₹98 | Fill at ₹98 at `1795751220000000000`. | Initialized → Submitted → Accepted at `1795751220000000000`. Filled at `1795751280000000000` for ₹100, before the bar callback. |
| Resting ₹100 sell with next open ₹102 | Fill at ₹102 at `1795751220000000000`. | Initialized → Submitted → Accepted at `1795751220000000000`. Filled at `1795751280000000000` for ₹100, before the bar callback. |
