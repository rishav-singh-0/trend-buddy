# Trend Buddy

## Documentation

- [Glossary](GLOSSARY.md) for trading terms.
- [Product specification](docs/SPEC.md) for end-product scope and trading rules.
- [Design](docs/DESIGN.md) for approved screens and interface rules.
- [Technical specification](docs/TECHNICAL-SPEC.md) for what runs today and what to build next.
- [Architecture decisions](docs/adr/) and [research](docs/research/) for the reasoning behind the specs.

## Product architecture

![Architecture showing the dashboard, backend, external dependencies, and database](docs/architecture.svg)

Saved backtests pin snapshot revisions so live candle corrections preserve earlier run inputs. Axum launches the replay worker as a child process. The proposed NautilusTrader paper node shares one NSE feed connection across paper strategies, simulated execution, and live candles. Production hosting and the NSE feed provider remain open. [NautilusTrader integration proposal](docs/TECHNICAL-SPEC.md#nautilustrader-integration-proposal) · [Database decision](docs/adr/0004-local-timescaledb.md)

## Approved design previews

Run this from the repo root to serve the HTML prototypes.

```sh
python3 -m http.server 8765 --bind 127.0.0.1 --directory designs
```

Open the [design board](http://127.0.0.1:8765/index.html#approved).

## Local app

Start the app and PostgreSQL 17 with TimescaleDB Community Edition from the repo root.

```sh
docker compose up -d --build
```

Open [Dashboard](http://127.0.0.1:8080/) for workspace status and the stored one-minute Infosys candles for 31 December 2025. Open [Market Data](http://127.0.0.1:8080/market-data) to inspect or import a snapshot. The app listens on the local machine. A database with no imported sample shows the unavailable state. Use the sample loader below if you have the local download cache.

### GitHub sign-in

For local sign-in, register a GitHub OAuth App with callback URL `http://127.0.0.1:8080/auth/github/callback`. Set these entries in the ignored `.env` file and recreate the app service. Use the numeric GitHub account ID for the allowlist. [Register a GitHub OAuth App](https://docs.github.com/en/apps/oauth-apps/building-oauth-apps/creating-an-oauth-app)

```dotenv
APP_PUBLIC_ORIGIN=http://127.0.0.1:8080
GITHUB_CLIENT_ID=
GITHUB_CLIENT_SECRET=
GITHUB_ALLOWED_USER_ID=
```

With all four settings absent, local Compose opens the workspace directly on the loopback address. A partial configuration prevents startup. In GitHub mode, data requests and commands require a session. App restarts clear sessions.

### Recorded live candles

Open Market Data and select **Play recorded feed** to see a simulated stream with a candle correction, stale state, and a gap. The recording uses a separate candle series in TimescaleDB. Historical snapshot revisions retain their original candles.

After the recording finishes, save its closed candles as an immutable snapshot. The capture is labeled synthetic and opens in Market Data with its own revision and coverage.

### Upload a candle snapshot

Use **Import snapshot** on Market Data for one declared regular NSE session of one-minute candles for an instrument already in the catalog. The form includes a JSON example. Declare the adjustment policy as `raw` or `unknown`. Price values can use decimal strings, and timestamps use UTC epoch seconds. The app checks weekday and market hours and reports missing candles across the full declared session. Regular-session status comes from the upload declaration.

An identical import opens the existing revision. A corrected upload is stored as a distinct revision. The page URL retains the selected hash so it can be reopened.

### Replay Infosys

From **Dashboard**, choose **Run Infosys example** to run the compiled Infosys SMA crossover against the pinned 31 December 2025 archive session. Choose lookbacks or save a named preset, then step through committed candles or finish the replay. Open a saved run from **Backtests** or choose **Compare backtests** to select two completed runs. Replay uses one share, ₹10,000 starting cash, and zero charges and slippage for this workflow.

### Recorded paper trading

Open **Paper** to start the shared synthetic quote recording and add a strategy run. A run joins at the current playback position. The two compiled example strategies share the same cash account and displayed quote liquidity. A market order fills against the available bid or offer and cancels any unmatched shares.

After a gap or restart, reconcile the run and explicitly resume. Use the close review to retain the run's shares with a soft close or sell them through square-off. The recorded workspace uses gross P&L and immediate simulated proceeds. Broker charges, settlement credit and a permitted live NSE provider are pending.

## Local database

Start PostgreSQL 17 with TimescaleDB Community Edition from the repo root.

```sh
docker compose up -d db
```

The database-only command opens the existing `timescale_data` volume. App startup applies the database migrations, including on fresh volumes. [Current implementation](docs/TECHNICAL-SPEC.md#current-implementation)

Run `docker compose stop db` to stop the database. PostgreSQL data stays in the `timescale_data` volume. The previous Compose configuration used `postgres_data`, which still holds any data from the plain PostgreSQL stack. If Compose is installed as a standalone command, use `docker-compose` in place of `docker compose`.

### Local NSE candle sample

The local sample import covers 2021 through 2025 using timestamps in Asia/Kolkata. The public archive supplies candles and leaves its corporate-action adjustment policy unspecified. The current instrument catalog supplies symbols, tick sizes, and lot sizes. [Parquet archive](https://github.com/ganeshbiyer/Nse_Historical_Data/tree/af4d583e9bc0b5d7567b33bd5ec575cee5cbae3a) · [Instrument catalog](https://upstox.com/developer/api-documentation/instruments/)

To rerun the import with the local download cache and the initialized database running, use the loader.

```sh
uv run --with duckdb python scripts/load_nse_sample.py .scratch/nse-minute-sample
```

The loader requires coverage in all 60 months for each selected company. It keeps one copy of identical candles and omits invalid candles or conflicting values for the same minute. It publishes one snapshot revision per company and reuses identical content on reruns. The local `imported.jsonl` report lists the row count and snapshot hash per company. Data files and the report stay in the ignored `.scratch` directory.
