# Saved performance on rc12

Run `cargo +1.100.1 test --offline -p trend-buddy-strategy-core --test report_adoption`
from [backend](../../backend). The [fixtures](../../backend/strategies/core/tests/report_adoption.rs)
exercise the saved result, not a second account or execution path.

- **Drawdown.** Feed every successive equity ratio minus one, beginning with
  starting capital, to 0.71.0 MaxDrawdown. Multiply the negative fraction by
  −100 for positive percentage points. On 1,000 → 900 → 750 → 1,100 paise
  the candle-close decline is 25%, even though the session chart only sees
  1,100. Check ratios within 1e−10 percentage points on these fixtures;
  money and counts must match exactly. The chart's session-end episodes
  describe a different sampling interval and remain separate.
- **Wins.** WinRate accepts realized P&Ls, not order attribution. Subtract
  charges on both legs in integer paise before conversion. Net outcomes
  0, −1, +1, +8 (last forced) produce 1 of 3 and 2 of 4. Recover integer
  counts by rounding rate × cohort size. No exits means no rate (native NaN),
  not a loss. Keep the historical 0-of-0 counts and display a dash.
  An unmatched sale previously produced 0 of 0; suppress ambiguous wins.
  Tariffs still suppress wins and benchmark, not the closed trade count.
- **Benchmark.** The statistic API does not construct a portfolio. Equal
  500-paise budgets at 300 and 190 with one paise per order buy one and two
  whole shares, leaving 318 in cash. Mark the combined portfolio, not
  averaged stock returns: 768 at the trough (23.2%), 1,116 after exit fees.
