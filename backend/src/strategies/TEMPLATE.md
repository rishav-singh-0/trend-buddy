# Backend strategy template

Copy this outline when adding a strategy. Implement and verify the decision
function before listing its version in the backend catalog.

- **Identity:** stable ID, version, hypothesis, and link to the source rules.
- **Decision clock:** exchange timezone, cadence, triggering event, and the
  earliest eligible execution time. Distinguish the signal from the fill.
- **Point-in-time inputs:** dated universe, complete observation windows, price
  adjustment basis, calendar, vintages, and quote freshness. Specify history
  ordering and units. Never backfill missing observations with future data.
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

## Evaluating the built-in research strategies

- `GET /api/strategies/research` lists the ten IDs in research order and their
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
