# Trend Buddy

## Documentation

- [Glossary](GLOSSARY.md) for trading terms.
- [Product specification](docs/SPEC.md) for end-product scope and trading rules.
- [Design](docs/DESIGN.md) for approved screens and interface rules.
- [Technical specification](docs/TECHNICAL-SPEC.md) for what runs today and what to build next.
- [Architecture decisions](docs/adr/) and [research](docs/research/) for the reasoning behind the specs.
- [Deploy to an Ubuntu VPS](docs/VPS-DEPLOYMENT.md) for first-time setup, including Oracle Cloud networking.
- [Production runbook](docs/PRODUCTION.md) for health monitoring, backups, and recovery.

## Product architecture

![Architecture showing the dashboard, backend, external dependencies, and database](docs/architecture.svg)

Historical candle imports are pinned to immutable snapshot revisions. Private production uses a single-host design; the production paper feed still needs qualification. [Production runbook](docs/PRODUCTION.md) · [NautilusTrader integration proposal](docs/TECHNICAL-SPEC.md#nautilustrader-integration-proposal) · [Remaining work](TODO.md)

## Local app

From the repo root, build the app with BuildKit and start it with TimescaleDB:

```sh
docker-buildx build --load --tag trend-buddy-app --build-arg CARGO_BUILD_JOBS=2 . &&
docker-compose -f compose.yaml up -d
```

If Buildx and Compose are installed as Docker CLI plugins, use `docker buildx` and `docker compose` instead.

The local app opens on [Dashboard](http://127.0.0.1:8080/) with workspace status. [Import candles](#upload-a-candle-snapshot) from **Backtest setup**.

### Faster local app rebuilds

With TimescaleDB already running, rebuild and restart only the app:

```sh
docker-buildx build --load --tag trend-buddy-app --build-arg CARGO_BUILD_JOBS=2 . &&
docker-compose -f compose.yaml up -d --no-deps app
```

The first BuildKit build downloads and compiles the Rust dependencies. Later source-only changes reuse downloaded crates and compiled dependencies on the same builder. Use Buildx directly if `docker-compose build` falls back to the classic builder, which does not support these cache mounts.

### GitHub sign-in

For local sign-in, register a GitHub OAuth App with callback URL `http://127.0.0.1:8080/auth/github/callback`. Set these entries in the ignored `.env` file and recreate the app service. Use the numeric GitHub account ID for the allowlist. [Register a GitHub OAuth App](https://docs.github.com/en/apps/oauth-apps/building-oauth-apps/creating-an-oauth-app)

```dotenv
APP_PUBLIC_ORIGIN=http://127.0.0.1:8080
GITHUB_CLIENT_ID=
GITHUB_CLIENT_SECRET=
GITHUB_ALLOWED_USER_ID=
```

With all four settings absent, local Compose opens the workspace directly on the loopback address. A partial configuration prevents startup. In GitHub mode, data requests and commands require a session. App restarts clear sessions.

### Zerodha Kite CLI

**Zerodha Kite CLI** is a separate option in Settings for historical candles, live paper data, and broker reads. It uses the CLI session in the environment running the backend, not the existing Zerodha OAuth connection. After selecting it as the execution broker, **Portfolio** shows its holdings and **Deploy → Live → Orders** shows today's orders and trades. Real-money submissions remain disabled.

The Docker image includes a Linux copy of `kite`. Your macOS installation and login are separate. After rebuilding and starting the Compose app, sign in from a terminal:

```sh
docker compose up -d --build app
docker compose exec app kite auth login
```

The local Compose app keeps the session in the `kite_config` volume. Run the same login command again when the session expires. With standalone Docker or the production Compose file, mount a private persistent volume at `/var/lib/trend-buddy/kite` if you want the CLI session to survive container recreation.

If you prefer to use your macOS CLI session, run the backend natively as the same OS user who ran `kite auth login`, with Kite CLI 0.3.0 or later on the backend's `PATH`. To run against your local Compose database, stop the Compose app before publishing the database port to loopback. Only one backend should run its workers against this database:

```sh
docker compose stop app
docker compose -f compose.yaml -f - up -d db <<'YAML'
services:
  db:
    ports:
      - "127.0.0.1:55432:5432"
YAML

npm --prefix frontend ci
npm --prefix frontend run build
cargo +1.100.1 build --locked --manifest-path backend/Cargo.toml --workspace --bins
run_dir="$(mktemp -d)"
ln -s "$PWD/frontend/dist" "$run_dir/public"
app="$PWD/backend/target/debug/trend-buddy"
(cd "$run_dir" && DATABASE_URL=postgres://trend_buddy:local_development@127.0.0.1:55432/trend_buddy "$app")
```

Open [the host app](http://127.0.0.1:8080/). Kite live paper runs stream full NSE equity quotes over WebSocket during regular trading hours and use completed one-minute candles from Kite history. Runs keep their original feed when you change Settings. If the CLI session expires, renew it with `kite auth login`.

For backtests, select **Zerodha Kite CLI** under **Historical data provider (backtests)** and save. The live feed and execution broker selections do not change backtest history. A missing CLI or expired session stops the run with a setup error; it does not switch to Yahoo. Turn off **Allow yfinance fallback for unavailable candle data** if you want runs to use only the selected provider.

For development without real market data, launch the [isolated mock market stack](tools/mock-market-data/README.md).

### Historical NSE session eligibility

For provider-backed NSE equity backtests covering 3 August–6 December 2026, Trend Buddy looks for traded stock derivatives in the official NSE report for each session date. This establishes auction eligibility without using a ticker list in the calendar. An absent symbol or unavailable report does not prove ineligibility.

Set `NSE_INSTRUMENT_MASTER_PATH` to use a source-backed JSON instrument master instead, including cases where historical records establish non-eligibility. Use historical NSE security/contract records or dated exchange notices, not a current symbol list. Don't stretch a daily record across dates it doesn't establish.

The document format is `{"source":"NSE master reference","instruments":[{"symbol":"EXAMPLE","from":"2026-12-04","to":"2026-12-04","closingAuction":true}]}` (illustrative only; replace with verified entries). The bounds are inclusive. Overlap or missing eligibility blocks the affected run instead of inferring trading hours from missing candles. Saved runs keep their original snapshots.

For Compose, mount the file read-only and set the environment variable to its container path:

```yaml
services:
  app:
    environment:
      NSE_INSTRUMENT_MASTER_PATH: /app/nse-instruments.json
    volumes:
      - ./nse-instruments.json:/app/nse-instruments.json:ro
```

### Upload a candle snapshot

1. Prepare a JSON file with one-minute candles you are authorized to use from a completed regular NSE cash-equity session. In **Backtest setup**, expand **Import candle data**, then **JSON format** for the file structure.
2. For a symbol absent from the catalog, include an `instrument` object with `tickSize` (a positive plain decimal price increment, with up to six decimal places) and `lotSize` (a positive integer share count). Use values from your instrument data. The import registers the symbol as an NSE equity denominated in INR. For an existing symbol, you can omit `instrument` and the app retains its catalog values.
3. Set the adjustment policy to `raw` or `unknown`. Use UTC epoch seconds for minute starts and decimal numbers or strings for prices. Choose the file and select **Import snapshot**. The app checks weekday and market hours, then refreshes the symbol catalog. Backtest setup reports missing candles if they prevent a run from starting. Regular-session status comes from the upload declaration.

An identical import reuses the existing revision. A corrected upload is stored as a distinct revision.

### Historical backtesting

In **Strategies**, configure SMA and choose a stock pool. Continue to **Backtest setup**, choose dates and enter starting capital and slippage. The backend resolves and pins candle inputs. Choose no charges, a custom fixed charge, or a simulated Zerodha or Groww tariff, then select **Start backtest**. **Backtests** shows queued, running, and saved results, including the decision trace and, for runs without a broker tariff, the buy-and-hold comparison. Same-input reruns require the original deployed build.

**Turn of the month** also supports backtesting. Select a raw NIFTYBEES candle range imported with a declared exchange calendar, then attach an [ETF observation file](docs/TECHNICAL-SPEC.md#turn-of-the-month-observation-file). The report compares the month-end strategy, buy and hold, and an equally timed window starting on the 10th session. The chosen observation file is saved with the run. This model supports fixed per-fill charges and slippage, not broker tariffs or live orders.


**Opening Range Breakout** also supports backtesting with raw one-minute candles and an [observation file](docs/TECHNICAL-SPEC.md#opening-range-breakout-observation-file). It supports fixed costs and slippage, not broker tariffs or live orders. The remaining cash-equity research strategies can be configured but do not yet have historical execution adapters. Archive snapshots without a pinned calendar replay only observed regular-hours candles (09:15 to just before 15:30 IST). They cannot identify completely missing sessions. To replay special hours, publish a revision with a declared calendar; the original archive rows are unchanged.

### Recorded paper trading

Open **Paper** to start the shared synthetic quote recording and add a strategy run. A run joins at the current playback position. The two paper strategies share the same cash account and displayed quote liquidity. A market order fills against the available bid or offer and cancels any unmatched shares.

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
