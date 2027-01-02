# NautilusTrader backtest probe

The headless probe exercises the native Rust strategy submission API on NautilusTrader `0.69.0`. The tests submit through `Strategy::submit_order` and observe public order events from a simulated NSE cash venue with zero fees and slippage. The raw OHLC baseline uses external one-minute bars dated at their close and post-only limits with the native fill-on-touch probability set to zero. A native buy seeds one share before each sell limit.

## Run the probe

Use Rust 1.100 or newer. The commands below were verified with 1.100.1 and cached dependencies. Run from the repository root.

```sh
cargo test --manifest-path backend/Cargo.toml --locked --offline
cargo test --manifest-path backend/Cargo.toml --locked --offline --test backtest_adoption -- --ignored --test-threads=1
```

The first command runs the candidate execution tests and the raw OHLC observations. The second intentionally fails the five raw OHLC product criteria and prints their order traces. Remove `--offline` if dependencies need to be downloaded.

## Candidate execution through synthetic quotes

The candidate disables venue matching on strategy bars and feeds it synthetic quotes generated from each observed candle. At a shared timestamp the engine processes the prior candle's close quote and completed bar, then the next candle's opening quote. The strategy records its close decision and submits a due market order when the opening quote is available. A public `FillModel` supplies simulated liquidity for resting limits. Prices and sizes on this feed are simulation assumptions. The low and high quotes use a fixed low-first order immediately before each close, and their timestamps do not represent observed intraminute prices. The resting-limit cases cover single-share orders, zero slippage and enough simulated liquidity to fill in full.

| Fixture | Observation |
|---|---|
| Close crossover, next open, and final candle | The ₹100 crossover fills at the observed next candle's ₹103 open through the native strategy API. At the backtest cutoff the crossover still produces a decision, and its intent remains unsubmitted. |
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

### Import multiple sessions

Historical imports also populate an instrument/time index per source, interval
and adjustment policy. Overlaps use the newest imported revision for each
timestamp; an omitted candle does not remove an earlier observation. Publishing
a calendar for an older archive updates the index's schedule, not its prices.
Calendar windows determine which stored observations are eligible for a
backtest. Verified closures and open days with no observations remain distinct.
The built-in `recorded-demo` / `synthetic` series is excluded from the index.
Overlapping calendars take the newest calendar revision for each date. Legacy
revision reads continue to return their original values. The migration blocks
legacy candle and calendar writes while it backfills the index.
An old process already running can still write imports after migration 0021;
restarting an older binary against the upgraded database is not supported
because SQLx rejects migrations missing from that binary. Do not run the old
and new backtest workers together during rollout: each worker executes only
its own build.

For date-based backtests, assign one historical series to each instrument
before launching. In Backtest Setup, expand **Import candle data** and select
**Use this series as the backtest source** when uploading a range with a verified
calendar. This replaces any current assignment for that symbol. An archive
without a calendar is not enough to run a date-based backtest.

To assign an already-imported series directly in the database, replace the
symbol and source in this example:

```sql
INSERT INTO instrument_history_assignments (instrument_id, series_id)
SELECT i.id, s.id FROM candle_series s
JOIN instruments i ON i.id = s.instrument_id
JOIN venues v ON v.id = i.venue_id
JOIN data_sources d ON d.id = s.data_source_id
WHERE v.code = 'NSE' AND i.asset_class = 'equity' AND i.symbol = 'INFY'
  AND d.code = 'Trader archive' AND s.interval_code = '1m' AND s.adjustment_policy = 'raw'
ON CONFLICT (instrument_id) DO UPDATE SET series_id = EXCLUDED.series_id;
```

Backtest Setup checks the assigned series for every requested date, including
strategy warm-up dates. It will not queue a run if a calendar day is unverified
or a trading window has missing candles. It pins a private copy of the inputs
and the source calendar ID for each date so later corrections cannot alter a
saved run. Outside the bundled calendar, the import needs a source-backed
calendar even when the `sessions` array contains only one session. Declare
verified closures before or after the open sessions when the requested range
includes those dates.

Automatic provider backfill is not yet connected; populate missing historical
data and retry. Saved legacy runs retain their original revisions, and reruns
require the original worker build.

The Backtest setup JSON uploader and `POST /api/market-data/snapshots` also accept
one NSE cash-equity range. Keep the single-session metadata and use a
`sessions` array in place of the top-level `sessionDate` and `candles`.
For example, this payload contains synthetic candles:

```json
{
  "symbol": "INFY",
  "venue": "NSE",
  "interval": "1m",
  "source": "Synthetic sample",
  "adjustmentPolicy": "raw",
  "sessionKind": "regular",
  "instrument": {"tickSize": "0.05", "lotSize": 1},
  "sessions": [
    {
      "sessionDate": "2026-11-27",
      "candles": [{"time": 1795751100, "open": 100, "high": 100, "low": 100, "close": 100, "volume": 1}]
    },
    {
      "sessionDate": "2026-11-30",
      "candles": [{"time": 1796010300, "open": 101, "high": 101, "low": 101, "close": 101, "volume": 1}]
    }
  ]
}
```

The verified calendar `nse-cm-2026-11-23-to-30-v1` supports any contiguous
selection of two to five regular sessions during 23–30 November 2026
inclusive. The regular dates are 23, 25, 26, 27 and 30 November. The exchange
holiday on the 24th and the weekend on the 28th–29th are recorded as closed
when they fall between the first and last selected sessions. Use every regular
date within the selection, with an empty `candles` array if the source has no
data for a particular session. At least one candle is required across the
range. The upload limit is 1 MiB and 750 rows per session, including duplicates.

The verified dates use the equity trading hours, Capital Market holiday
circular, NSE Clearing trade schedule and the 28 November mock session
circular. Update the calendar ID whenever the verified calendar changes.
[NSE market timings](https://www.nseindia.com/static/market-data/market-timings)
[CMTR71775](https://nsearchives.nseindia.com/content/circulars/CMTR71775.pdf)
[CMPT76729, p. 6](https://nsearchives.nseindia.in/content/circulars/CMPT76729.pdf#page=6)
[CMTR77645](https://nsearchives.nseindia.com/content/circulars/CMTR77645.pdf)

For a range outside the bundled dates, include a top-level `calendar` object
alongside `sessions`. This is an example of the calendar fields for a range
with regular sessions on 23 and 25 November.

```json
{
  "calendar": {
    "source": "NSE Capital Market circular CMTR71775",
    "days": [
      {"sessionDate": "2026-11-23", "kind": "regular"},
      {"sessionDate": "2026-11-24", "kind": "closed"},
      {"sessionDate": "2026-11-25", "kind": "regular"}
    ]
  }
}
```

Use the name or URL of the exchange source as the reference. Include each
calendar date from the first to the last entry in `sessions` exactly once.
Include a `sessions` entry for each open date and omit `closed` dates.
A `regular` date uses 09:15–15:30 IST. A `special` date replaces those hours
with the exchange-published normal-market window, for example
`{"sessionDate":"2022-10-24","kind":"special","opensAt":"18:15","closesAt":"19:15"}`
from [NSE/CMTR/54023](https://archives.nseindia.com/content/circulars/CMTR54023.pdf).
Use `HH:MM` in IST for the bounds and UTC epoch seconds for candle starts.
The end is exclusive; the last expected minute in this example starts at 19:14 IST.

The upload returns the first session and the shared revision ID.
`GET /api/market-data/snapshots/{revision}?sessionDate=2026-11-30`
reads just the selected day's candles and gaps. The `range` field on each
response includes the calendar ID and the dates with their outer half-open bounds.
Closed days have null bounds. A split day also returns `tradingWindows` for
the selected date, in UTC epoch seconds. Trader-declared calendars include
`range.calendarSource` and have a calendar ID derived from the source
reference and normalized schedule. Changes to the schedule, reference, or
candles publish a new revision. Retrying the same normalized input reuses
the existing revision.

### Publish a calendar for an existing archive

`POST /api/market-data/snapshots/{archiveRevision}/publish-calendar`
uses the candles already stored for that revision. Send a `calendar` covering
every date of the original archive (up to 2,192 calendar dates), including any
closed dates at the ends. Reuse the same verified calendar for all symbols
that will trade together. No candle data is uploaded.

For a date with a trading halt or a split session, supply an ordered `windows`
array instead of the single pair of bounds. Use only normal-market hours. For
example, the NSE outage on 24 February 2021 had the following windows
([SEBI halt report](https://www.sebi.gov.in/sebi_data/attachdocs/feb-2021/1614256948318.pdf),
[NSE 2021 annual report](https://nsearchives.nseindia.com/s3fs-public/inline-files/NSE%20Annual%20Report%202021_0.pdf#page=148)):

```json
{
  "sessionDate": "2021-02-24",
  "kind": "special",
  "windows": [
    {"opensAt": "09:15", "closesAt": "11:40"},
    {"opensAt": "15:45", "closesAt": "17:00"}
  ]
}
```

If the archive contains a candle outside the verified windows, publication
fails unless the request includes it in `exclusions` as
`{"time": 1614160800, "reason": "Reopening pre-open, not continuous trading"}`.
Use each row's exact UTC epoch seconds, not a time range. Exclusions cannot
remove an executable candle. The new revision records its source archive and
the reasons; the original stays unchanged. Identical requests reuse the same
revision. Select the new revision for each symbol in Backtest setup.

## Indian equity research strategies

The backend exposes ten point-in-time strategy evaluators through the API and
as standalone Cargo binaries. See the
[strategy template and API contract](src/strategies/TEMPLATE.md) and the
[original rules](../lab/indian-equity-strategies/README.md). These evaluators
produce decisions from supplied inputs; they do not run a backtest or place live orders.

## Paper deployment with a recorded source

Without configuration, the paper worker uses the bundled synthetic INFY
fixture. Set `PAPER_RECORDING_PATH` to either a JSON recording or a directory
of JSON recordings (one file per NSE instrument). The server maps the strategy's
selected instruments to those files automatically. Deployment review shows
the recording revision for each instrument. This is replay, not a live
provider or a broker connection.

Each file contains a `revision`, an `instrument` such as `BEL.NSE`, and
time-ordered `frames`. Each quoted frame carries a `quote` with
`bidPaise`, `askPaise`, `bidShares`, and `askShares`. A frame that also
delivers a completed one-minute candle supplies `closePaise` and uses the
minute-end UTC timestamp in `time`. Provide enough consecutive closes for
the strategy's lookback. The runtime merges recordings by timestamp; a quote
is never reused for a different stock or used to fill the decision that was
generated on its frame.

Start playback from Deploy, then confirm your strategy from Strategies.
Confirmation launches all selected stocks together and splits the starting
allocation evenly by instrument. Each stock has its own orders and position;
the deployment page links the stock runs. Every run pins its build and
recording hash. Replacing files does not migrate existing runs to new sources.

For Docker Compose, mount the recordings directory read-only into the app
container and set `PAPER_RECORDING_PATH` to the mounted path in the app's
environment.

### Workspace data providers

In Settings, choose Live data, Historical data, and Execution broker independently.
Upstox incoming quotes are for private paper trading. Set `UPSTOX_ACCESS_TOKEN`
on the server (not in browser settings), then pick Upstox for Live data. Update the
server token when it expires. The preview verifies the selected NSE symbols against
Upstox; a deployment outside market hours waits for the exchange to open and gets
consecutive completed minute closes before evaluating. Use `feed=replay` on the
deployment review URL only for recorded testing.

New backtests automatically try the selected historical provider and, if enabled,
yfinance. The currently registered backtest adapters read native one-minute NSE
candles. The opening-range adapter uses its required earlier warm-up date. Each
provider must cover the whole required range before the backtest can pin it. Readable
pre-existing imports and saved revisions are kept; an incomplete download never
replaces an assignment. Zerodha history needs the existing Kite login and a plan
with historical API access. The container ships yfinance; for a native server
install `yfinance==1.8.0` into a virtualenv and set `YFINANCE_PYTHON` to its Python.

Coverage is verified independently of returned prices. A native server may set
`NSE_CALENDAR_PATH` to a JSON calendar declaration (the same `source` and `days`
object accepted by snapshot imports). Otherwise the acquisition uses consistently
declared NSE sessions already in the workspace and queries the public Upstox
timings endpoint for missing dates. An unverified date is not inferred from missing prices.
