# Trend Buddy

## Documentation

- [Glossary](GLOSSARY.md) for trading terms.
- [Product specification](docs/SPEC.md) for release scope and trading rules.
- [Design](docs/DESIGN.md) for approved screens and interface rules.
- [Technical specification](docs/TECHNICAL-SPEC.md) for what runs today and what to build next.
- [Architecture decisions](docs/adr/) and [research](docs/research/) for the reasoning behind the specs.

## Approved design previews

Run this from the repo root to serve the HTML prototypes.

```sh
python3 -m http.server 8765 --bind 127.0.0.1 --directory designs
```

Open the [design board](http://127.0.0.1:8765/index.html#approved).

## Local app

Start the Svelte app, API, and PostgreSQL 17 with TimescaleDB Community Edition using Docker Compose. The API applies SQLx migrations before it starts listening.

```sh
docker compose up --build -d
```

Open the [local app](http://127.0.0.1:8080). The technical spec lists the screens and endpoints available today. [Current implementation](docs/TECHNICAL-SPEC.md#current-implementation)

Vite dev and preview servers forward `/api` requests to the app on port 8080. Keep the Compose app running when testing backtests through Vite.

The health endpoint checks PostgreSQL. It returns HTTP 200 on success and HTTP 503 if the database is unavailable.

```sh
curl -fsS http://127.0.0.1:8080/api/health
```

Run `docker compose down` to stop the stack. PostgreSQL data stays in the `timescale_data` volume. The previous Compose configuration used `postgres_data`, which still holds any data from the plain PostgreSQL stack. If Compose is installed as a standalone command, use `docker-compose` in place of `docker compose`.

If your network requires an npm mirror and your local npm already uses it, build with that registry before starting the stack.

```sh
docker compose build --build-arg NPM_CONFIG_REGISTRY="$(npm config get registry)"
docker compose up -d
```
