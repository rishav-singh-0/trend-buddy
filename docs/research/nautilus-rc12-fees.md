# rc12: scheduled-close cash-equity fees

NautilusTrader v2.0.0rc12 (Rust 0.71.0), simulated NSE cash account. No broker connection.

**First mismatch.** With 1,000,000 paise, buy one INFY for 900,000 and liquidate at 500,000 the same day. The previous zero maker/taker setting for Zerodha V1 omitted the 1,069-paise delivery estimate from the native buy. The sell reclassifies the trade and refunds 294 paise. Removing the gross-cash adjustment made the native account check fail: gross 600,000 versus net 599,225.

**Verified change.** Keep the built-in zero and fixed models. For named and asymmetric profiles, the native venue's Rust `FeeModel` returns the signed amount already quoted for the authorized one-share IOC. The fill must match the authorization and commission. Only a confirmed fill commits the itemized tariff ledger. Native ending cash must equal reported net cash, without adding fees back.

| Same fills, paise | Cash after buy | Cash after cutoff |
| --- | ---: | ---: |
| No charges | 100,000 | 600,000 |
| Fixed 16 per fill | 99,984 | 599,968 |
| Zerodha NSE cash V1 | 98,931 | 599,225 |
| Groww NSE cash V1 | 97,869 | 598,069 |

Run `cargo +1.100.1 test --offline --bin trend-buddy backtests::native_replay` in the backend. Fixtures also cover rejected funding, account-day STT rounding across stocks, same-day delivery buyback, a one-paisa sale, and Groww DP at 9,900 versus 10,000 paise. With a disposable TimescaleDB DATABASE_URL, run `cargo +1.100.1 test --offline --bin trend-buddy sma_launch_runs -- --ignored` for stored profile reruns.

**Blocked beyond this seam.** A historical launch owns one strategy and one simulated account. Two independent launches are not a joint account. For example, two strategies selling one previously held INFY each for the same amount on the same day must share one 1,534-paise Zerodha DP debit (767 each). Combining separate runs would debit another 1,534 on the second sale. Paper supports shared strategies but explicitly excludes fees. Neither interface supplies a costed joint account trace. A stock pool is not evidence of cross-strategy attribution.

The cash account posts proceeds on the fill. The stored frames expose cash and reservations, not a pending sale, credit and a dated settlement replacing that credit. The first overnight holding sold thus lacks a separate pending-proceeds event. A signed commission can change the amount, not schedule that transition. Immediate net cash parity does not certify dated settlement or multi-strategy buying power. Do not infer either by summing independent results.
