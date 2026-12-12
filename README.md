# Trend Buddy

## Documentation

- [Glossary](GLOSSARY.md) for trading terms.
- [Product specification](docs/SPEC.md) for end-product scope and trading rules.
- [Design](docs/DESIGN.md) for approved screens and interface rules.
- [Technical specification](docs/TECHNICAL-SPEC.md) for what runs today and what to build next.
- [Architecture decisions](docs/adr/) and [research](docs/research/) for the reasoning behind the specs.
- [Production runbook](docs/PRODUCTION.md) for the private host, health monitoring, and recovery.

## Product architecture

![Architecture showing the dashboard, backend, external dependencies, and database](docs/architecture.svg)

Saved backtests pin snapshot revisions so live candle corrections preserve earlier run inputs. Axum launches the replay worker as a child process. The proposed NautilusTrader paper node shares one NSE feed connection across paper strategies, simulated execution, and live candles. Production hosting and the NSE feed provider remain open. [NautilusTrader integration proposal](docs/TECHNICAL-SPEC.md#nautilustrader-integration-proposal) · [Database decision](docs/adr/0004-local-timescaledb.md)

## Local app

Start the app and PostgreSQL 17 with TimescaleDB Community Edition from the repo root.

```sh
docker compose up -d --build
```

The local app opens on [Dashboard](http://127.0.0.1:8080/) with workspace status and the preferred example. The initial example is the one-minute Infosys session from 31 December 2025 when its archive is available. Open [Market Data](http://127.0.0.1:8080/market-data) to inspect or import a snapshot. In a fresh workspace, use [Import candles](#upload-a-candle-snapshot) to open your first snapshot.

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

1. Prepare a JSON file with one-minute candles you are authorized to use from a completed regular NSE cash-equity session. Open **Market Data**, then expand **JSON format** under **Import candles** for the file structure.
2. For a symbol absent from the catalog, include an `instrument` object with `tickSize` (a positive plain decimal price increment, with up to six decimal places) and `lotSize` (a positive integer share count). Use values from your instrument data. The import registers the symbol as an NSE equity denominated in INR. For an existing symbol, you can omit `instrument` and the app retains its catalog values.
3. Set the adjustment policy to `raw` or `unknown`. Use UTC epoch seconds for minute starts and decimal numbers or strings for prices. Choose the file and select **Import and open**. The app checks weekday and market hours, then opens the snapshot with its provenance and missing candles across the declared session. Regular-session status comes from the upload declaration.

An identical import opens the existing revision. A corrected upload is stored as a distinct revision. The page URL retains the selected hash so it can be reopened.

### Run a historical backtest

In **Market Data**, open a regular session and choose **Use for backtest**. To use it from Dashboard in future, confirm **Save as workspace example**. The example preference survives a restart.

Choose lookbacks or save a named preset, then step through committed candles or finish the replay. For several sessions, [import a single range revision per equity](backend/README.md#import-multiple-sessions) and choose the start and end sessions in setup. Additional stocks must cover the same selected sessions and share one replay account.

Under **Simulation cost profile**, choose zero costs or save and select a named profile with a fixed simulated order charge and adverse slippage per share. Open a saved run from **Backtests** or choose **Compare backtests** to see its original inputs, cost profile, and results. The compiled SMA uses one share per order and ₹10,000 in starting cash.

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
