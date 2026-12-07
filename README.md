# Trend Buddy

Start the local dashboard, API, and PostgreSQL database with Docker Compose.

```sh
docker compose up --build -d
```

Open [Trend Buddy](http://127.0.0.1:8080) and select **Inspect sample** to follow a buy decision through its simulated order and fill. The sample uses illustrative candles and events while the replay API is being built.

Vite dev and preview servers forward `/api` requests to the app on port 8080. Keep the Compose app running when testing backtests through Vite.

The sidebar reports database connectivity. The health endpoint runs a PostgreSQL query and returns HTTP 200 when it succeeds or HTTP 503 when PostgreSQL is unavailable.

```sh
curl -fsS http://127.0.0.1:8080/api/health
```

Run `docker compose down` to stop the stack. PostgreSQL data stays in the named volume. If Compose is installed as a standalone command, use `docker-compose` in place of `docker compose`.

If your network requires an npm mirror and your local npm already uses it, build with that registry before starting the stack.

```sh
docker compose build --build-arg NPM_CONFIG_REGISTRY="$(npm config get registry)"
docker compose up -d
```
