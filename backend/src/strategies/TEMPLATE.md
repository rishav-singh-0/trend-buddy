# Backend strategy template

Copy this outline when adding a strategy. Implement and verify the decision
function before listing its version in the backend catalog.

- **Identity and metadata:** stable ID, version, and the strategy metadata
  below. Keep the hypothesis and link to the source rules with the strategy.
- **Decision clock:** exchange timezone, cadence, triggering event, and the
  earliest eligible execution time. Distinguish the signal from the fill.
- **Point-in-time inputs:** dated universe, complete observation windows, price
  adjustment basis, calendar, vintages, and quote freshness. Specify history
  ordering and units. Never backfill missing observations with future data.
- **Backtest warm-up:** declare a target number of completed candles per
  instrument and signal interval (zero if unused). The count may depend on
  effective strategy settings. Request those candles before the scored period
  and pin the ones available. A shortfall, including zero available candles,
  does not block launch. Seed indicators without orders, fills, or P&L, then
  continue warming up in range and skip decisions until the indicators are
  ready. Declare any mandatory historical observations separately.
- **Portfolio inputs:** start-of-day/net equity, available cash or margin,
  actual filled positions, open trades and daily entry counts, as applicable.
- **Output:** a skip with the missing requirement, a hold, a scheduled entry
  or exit, or a complete set of target weights (including an empty set to
  liquidate). Attach the reason and the features used to make the decision.
- **Execution requirements:** order side, size caps, whole units/lots,
  expiration and retry policy, costs, stops, and paired-leg constraints.
  The evaluator emits intents; the execution layer owns fills, reservations,
  partial/broken legs, settlement, fees, and the audit ledger.
- **Verification:** write a hand-check fixture, threshold tests, and a
  missing-data or look-ahead test. Identify the baseline and costs for a
  historical comparison. Do not label a strategy backtest-ready until its
  data and execution contracts are supported.

The research endpoint accepts caller-supplied, as-of observations. A session
number is a consecutive exchange-session ordinal, not a calendar day. Returns,
weights, rates, and slippage are fractions; prices, amounts and turnover are
in INR. Input histories are oldest first. See each typed input for its
specific data requirements.

## Strategy metadata

Declare metadata in the backend definition when authoring each strategy
version. It is published with that version in the catalog, not stored on
presets or edited in the UI. Use the existing catalog `label` for the title
and `summary` for a one-sentence description of the entry idea.
Discovery labels are not validation rules. Supported run timeframes, by
contrast, declare a capability and must be enforced when starting a run.

| Field | Starter values and usage |
| --- | --- |
| Traded instruments | Equity, Futures, Options, ETF, Mutual Fund. List what the strategy trades. “F&O” can group Futures and Options in the UI; an F&O-eligible stock is still Equity when the cash stock is traded. |
| Position direction | Long, Short, or both. A sell that closes a long position does not make the strategy Short. |
| Holding horizon | Intraday, Short term, Medium term, Long term. Use Intraday for strategies designed to close within the session; for other horizons, describe the intended holding period rather than guessing a cutoff. |
| Signal timeframes | List the candle intervals the rules use for signals, such as `1m`, `5m`, `15m`, `1h`, `1d`, and `1w`. Omit for rules without a candle interval. Keep auxiliary inputs, decision cadence, and supported backtest intervals separate. |
| Supported run timeframes | Declare `Any` when the strategy imposes no interval restriction, or list the allowed intervals explicitly (for example, `1h` and `1d`). `Any` does not add intervals to a runner that cannot execute them. |
| Market-cap focus | Large cap, Mid cap, Small cap. Only assign when the rules deliberately target these segments. Omit for broad or unspecified universes. |
| Tags | Use reusable labels for the method or signal: Breakout, Gap Failure, Momentum, Mean Reversion, Volume, Fundamentals, Event-driven, Seasonality, Pairs, Basis Arbitrage. Use Volume when volume informs the strategy, not merely because the data has a volume column. |

Show the structured fields as badges and filters on the Strategies page
without duplicating them in the tag list. Each discovery filter starts at
`Any` (no restriction). Match any selected value within a field and all
selected fields across the filters. This filter default is distinct from a
strategy declaring `Any` supported run timeframe. Backtest setup does not
need discovery filters. Classify existing strategies from their rules, leave
optional fields blank when they don't apply, and don't assign an “Other” tag.
Backtest and paper availability come from published capabilities, not tags.

**Example — Failed gap-up short** (`failed_gap_up_short`, version 1):

- **Description:** Short a stock that gaps up and breaks below its opening
  range before the gap fills.
- **Traded instruments:** Equity · **Position direction:** Short ·
  **Holding horizon:** Intraday · **Signal timeframe:** `5m`
- **Run timeframe:** `5m`
- **Tags:** Gap Failure, Breakout
- **Eligibility note:** F&O-eligible cash equities; this is not a futures or
  options strategy. The prior close is a reference input, not a daily signal.

## Evaluating the built-in research strategies

- `GET /api/strategies/research` lists the research IDs and their
  data requirements. `POST /api/strategies/research/evaluate` takes
  `{"strategy":"<id>","input":{...}}`. Both use the application's existing
  API authorization.
- `GET /api/strategies/catalog` publishes versioned parameter definitions and
  symbol requirements. SMA and the eight cash-equity strategies support versioned
  presets at `/api/strategies/{id}/versions/{version}/presets`. An evaluator's
  input may include a `parameters` object keyed by the published fields; omitted
  fields use that version's defaults. Send only the saved preset's `parameters`,
  not the preset name or the entire preset record. Parameters never stand in for
  point-in-time observations.
- The request structs in the [strategy crates](../../strategies/) define the shapes. For pairs,
  use phases `form`, `close`, `open`, and `timed_exit`. For basis, use
  `scan` and `manage`; for breadth, use `close` and `open`. The caller
  feeds the pair model and actual open contracts back on later decisions.
- Feed complete dated snapshots of the requested universe. Select the
  applicable close, 09:20 pairs event or 11:00 basis event using the published
  exchange schedule; pass only observations known at that event. Intraday
  minutes are IST minutes after midnight, quote timestamps are Unix
  milliseconds, and event/open timestamps are Unix seconds.
- For intraday entries, submit the same observed window with the scheduled
  opening quote to apply entry filters and size the candidate. Compare scores
  across simultaneous candidates before placing orders; update entry counts
  from actual fills. Use `intraday_exit` with an open position, its levels and a
  tradable bar to evaluate exits.
- For portfolio rebalances, a weight is a target, not an order. Apply the
  per-name cap at execution, sell first and use actual proceeds before buying.
  Event exits stay due until filled. Re-evaluate caps against the actual
  portfolio; do not assume a proposed exit has freed cash or exposure.
- The market-data importer and paper runner are
  not research execution adapters. This endpoint does not place orders,
  source the market data, prove historical performance, or simulate paired
  fills. An execution adapter must enforce the one-second paired fill
  deadline, flatten unpaired exposure, apply charges, and record outcomes.

For example, a Wednesday weekly breadth decision with no membership rows
reports missing coverage rather than setting exposure to cash:

```json
{
  "strategy": "market_breadth",
  "input": {"phase": "close", "week_end": true, "prior_invested": true,
            "held": true, "members": []}
}
```

## Standalone strategy binaries

Each strategy is a Cargo package under [strategies](../../strategies/) with
its own executable and evaluator. Use the catalog ID with underscores
replaced by hyphens as the Cargo package name. Build one package, or test
the whole workspace:

```sh
cargo build --manifest-path backend/Cargo.toml --locked -p market-breadth
cargo test --manifest-path backend/Cargo.toml --locked --workspace
```

The executable reads just the `input` object (no HTTP envelope) from stdin,
and writes one decision JSON object to stdout. It needs no server, database
or environment configuration. Malformed input causes a nonzero exit.

```sh
printf '%s\n' '{"phase":"close","week_end":true,"prior_invested":true,"held":true,"members":[]}' |
  cargo run --quiet --manifest-path backend/Cargo.toml --locked -p market-breadth
```

For `opening-range-breakout` and `failed-gap-up-short`, pass `-- --exit`
after the Cargo options to evaluate an open position using the same input
shape as the API's `intraday_exit` request. The HTTP API runs the standalone
executables from the same directory as the server. Build them together with
`cargo build --manifest-path backend/Cargo.toml --locked --workspace --bins`.
The Docker image bundles the executables; the API returns HTTP 503 if a
requested executable is missing.

## Adding a scheduled-close backtest strategy

Use the [SMA crate](../../strategies/sma-crossover/) as the example. In a new
directory under [strategies](../../strategies/), add a Cargo library that
depends on the shared strategy core and exports `src/backtest.rs` from its
library. That file exports `BACKTEST: CloseBacktest` with the versioned
definition, order tag, and per-run configuration. Its per-symbol
`CloseSignal` receives completed one-minute closes and the actual share count.
It starts fresh on a candle gap, buys one share from flat, or sells that share.
The shared Nautilus replay owns next-open execution, costs, cutoff liquidation,
and saved results. For higher run timeframes it delivers the last one-minute
close of each complete signal bar to the same evaluator. Intraday bars start
at each trading window's open; daily bars span the trading windows of a
session. Weekly bars require a date range covering the full Monday–Sunday
week. Missing source minutes invalidate their bar and reset warm-up at the
next complete bar. Replay fills and coverage still use one-minute candles.
Paper deployment retains its existing one-minute clock.

The backend build includes the opted-in source module and publishes its
catalog entry and backtest capability. Keep its imports to the standard
library and the shared strategy core; this path composes source modules,
not arbitrary crate dependencies. Run Cargo once without `--locked` to
refresh the workspace lockfile when adding a package. No handwritten server,
catalog, or browser registrations are needed.

This seam is for the scheduled-close, one-share model. It does not implement
other decision clocks, dated auxiliary observations, or new execution models.

## Adding a historical strategy with auxiliary observations

Keep the evaluator, version definition, observation schema, replay policy, and
strategy-specific fixtures in the same crate. Export `historical_backtest` from
the library and define its `BACKTEST: HistoricalBacktest` in
`src/historical_backtest.rs`. This is an opt-in entry point; do not add a
registry entry, server dependency, or strategy-specific form.

- `prepare` receives the resolved settings, requested dates, and observation
  JSON. Parse and validate observations, then return the first required candle
  date (including any warm-up) and an input-binding callback.
- The host loads the pinned candle revisions. The callback validates those
  candles against the strategy's input contract, then returns an executable
  replay. Leave database access, scheduling, and persistence in the host.
- Use the shared replay data, costs, and report functions. Specify execution
  timestamps and benchmark options with the report model rather than branching
  in the host on strategy IDs. Document and test any simulator assumptions that
  differ from NautilusTrader. An observation-backed simulator is not automatically
  eligible for paper trading.
- Provide observation guidance alongside the registration. Verify that the
  catalog exposes the version, the setup page can launch it, and the saved
  result preserves its inputs, timing, and costs.
