# rc12: simulated cash-equity fees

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

## Shared Paper account

Choose Zerodha NSE cash V1, Groww NSE cash V1 or explicit None on the first
deployment. Subsequent deployments share that tariff. The account lock
serializes competing choices. Older unpriced history stays fee-free. A legacy
run with remaining shares, active execution or a reservation pins the account
to None. An inactive, flat legacy archive does not select a tariff.

Native risk and the sandbox check the authorized quantity and execute IOCs.
The [Paper fee calculation](../../backend/src/paper_runs/fees.rs) reuses
the historical tariff rates. It reserves a conservative estimate before
dispatch, then bills only actual fills. Intraday quantities are matched
by stock in execution order within the IST day. Order-level fees use
executed turnover, not each partial fill in isolation. Zerodha delivery
DP is charged once per stock/day; Groww uses the delivery sell order.
Only applicable contributors share each component. Round cumulative
proportional amounts in quote-time, run-ID and order-ID order and assign
each difference, so attributed paise sum to the account charge. A later
fill can reclassify an earlier one; net cash and realized P&L change by
the fee difference, not by the full fee twice.

Verification used two strategies in a disposable 10,000,000-paise Paper
account, not two independent backtests. On synthetic-infosys-quotes-v1,
entry versions 1 and 2 each requested 20 shares. One bought eight at
150,050 paise; the other bought five at 149,500. Total turnover: 1,947,900.

| Account choice | Charges (paise) | Cash (paise) | Reserved (paise) |
| --- | ---: | ---: | ---: |
| None | 0 | 8,052,100 | 2,736,000 |
| Zerodha | 2,265 | 8,049,835 | 2,740,283 |
| Groww | 4,564 | 8,047,536 | 2,741,674 |

The API rejected missing and conflicting selections. On each restart the
balances, charges and holds matched. A pre-tariff database still showed
eight shares and unchanged orders without retroactive charges. Separate
fixtures cover shared DP debits, waiver thresholds and buybacks.

**Simulation rule.** Local and Remote Paper make net sale proceeds available
immediately, as historical simulation does. The balance is labeled simulated.
A later charge adjustment changes cash only by the difference. This is not evidence of broker buying
credit or a dated settlement. No verified settlement calendar or broker
credit feed is present. Do not substitute a weekday rule or assume the
next observed candle proves settlement.
