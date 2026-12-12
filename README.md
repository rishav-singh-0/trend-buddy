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

## Local database

Start PostgreSQL 17 with TimescaleDB Community Edition from the repo root.

```sh
docker compose up -d db
```

The Compose app build is pending the frontend and backend rebuild. The database-only command opens the existing `timescale_data` volume and leaves schema migration to a separate step for fresh volumes. [Current implementation](docs/TECHNICAL-SPEC.md#current-implementation)

Run `docker compose stop db` to stop the database. PostgreSQL data stays in the `timescale_data` volume. The previous Compose configuration used `postgres_data`, which still holds any data from the plain PostgreSQL stack. If Compose is installed as a standalone command, use `docker-compose` in place of `docker compose`.

### Local NSE candle sample

The local sample import covers 2021 through 2025 using timestamps in Asia/Kolkata. The public archive supplies candles and leaves its corporate-action adjustment policy unspecified. The current instrument catalog supplies symbols, tick sizes, and lot sizes. [Parquet archive](https://github.com/ganeshbiyer/Nse_Historical_Data/tree/af4d583e9bc0b5d7567b33bd5ec575cee5cbae3a) · [Instrument catalog](https://upstox.com/developer/api-documentation/instruments/)

To rerun the import with the local download cache and the initialized database running, use the loader.

```sh
uv run --with duckdb python scripts/load_nse_sample.py .scratch/nse-minute-sample
```

The loader requires coverage in all 60 months for each selected company. It keeps one copy of identical candles and omits invalid candles or conflicting values for the same minute. It publishes one snapshot revision per company and reuses identical content on reruns. The local `imported.jsonl` report lists the row count and snapshot hash per company. Data files and the report stay in the ignored `.scratch` directory.
