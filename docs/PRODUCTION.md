# Private production host

Starting with a fresh Ubuntu server? Follow the [VPS deployment guide](VPS-DEPLOYMENT.md) first.

Run one app replica and TimescaleDB on the same always-on host. Axum starts the paper worker in the app process and launches replay workers as child processes. Use the standalone [production Compose file](../compose.production.yaml) for this deployment. [Hosting decision](adr/0006-single-host-production-with-off-host-backups.md)

The app registers the deployed replay executable in PostgreSQL at startup. Keep the worker artifacts with database backups so unfinished replays can resume across compatible deployments. The app can run the installed binary for its current build. To resume an older build, it verifies the retained bytes and launches them from a private executable directory under the system temporary directory. The restore check should cover an unfinished run created before a deployment change. Database write access belongs to the trusted deployment boundary because retained artifacts are executable.

## Credentials and HTTPS

1. Point a DNS name at the host. Register a GitHub OAuth App with homepage `https://<dns-name>` and callback `https://<dns-name>/auth/github/callback`. Use the numeric GitHub account ID of the single authorized trader. [Register a GitHub OAuth App](https://docs.github.com/en/apps/oauth-apps/building-oauth-apps/creating-an-oauth-app)
2. Create `/etc/trend-buddy/production.env` outside the checkout, readable only by the deployment operator (mode `0600`). Set `APP_PUBLIC_HOST` to the DNS name alone and supply `GITHUB_CLIENT_ID`, `GITHUB_CLIENT_SECRET`, `GITHUB_ALLOWED_USER_ID`, and `POSTGRES_PASSWORD`. Generate a URL-safe database password with `openssl rand -hex 32`. The same value initializes the database role and appears in the app's database URL. Store credentials in the operator's secret manager for recovery. Changing the env file for an existing volume requires changing the database role password as well.
3. Configure a host reverse proxy to terminate TLS for the DNS name and forward to `http://127.0.0.1:8080`. Redirect HTTP to HTTPS. Forward the site Host and scheme, preserve streaming responses without buffering, and keep `/health/live` and `/health/ready` on the host side of the proxy. Expose the proxy's web ports at the firewall. Port 8080 binds to host loopback and PostgreSQL has no published port.
4. Check out the chosen release under `/opt/trend-buddy`. Validate the configuration and start the services. Use the quiet validation command so rendered configuration containing credentials stays out of logs.

```sh
prod() { docker compose --env-file /etc/trend-buddy/production.env -f /opt/trend-buddy/compose.production.yaml "$@"; }
prod config --quiet
prod up -d --build
```

Check `prod ps` and `prod logs --tail=100 app db` from an operator session. Keep Docker access restricted because container environments hold credentials. From an external client, verify the certificate and HTTP redirect, sign in as the allowlisted account, and confirm a signed-out request to `/api/market-data/snapshots` returns 401. A restart requires a fresh sign-in.

## Health monitoring

Probe the following URLs from the host with a client timeout longer than two seconds. The app starts serving after database initialization and migrations.

| URL | Result |
| --- | --- |
| `http://127.0.0.1:8080/health/live` | Empty 200 when the HTTP process responds. |
| `http://127.0.0.1:8080/health/ready` | Empty 200 when the app can query PostgreSQL. Empty 503 on query failure or after two seconds. |

Check live-feed readiness separately before enabling live paper operation. The provider qualification and live charts and paper operation checks are pending production acceptance. Verify provider access during the NSE session, fresh quotes and candles, reconnect and interruption handling, and state recovery with open orders. Include historical replay, live charts, and paper operation in the final release check. [Paper operation requirements](SPEC.md#paper-operation) · [Integrated release check](TECHNICAL-SPEC.md#implementation-layers)

## Off-host backups

Schedule a whole-database custom-format dump at the cadence required for the acceptable recovery point. From a restricted staging directory, create and validate the dump before publishing it.

```sh
umask 077
archive="trend-buddy-$(date -u +%Y%m%dT%H%M%SZ).dump"
prod exec -T db pg_dump -U trend_buddy -d trend_buddy -Fc > "$archive.partial" &&
  prod exec -T db pg_restore --list < "$archive.partial" >/dev/null &&
  mv "$archive.partial" "$archive" &&
  sha256sum "$archive" > "$archive.sha256"
```

Transfer the dump and checksum to encrypted off-host storage with restricted access. Verify a read-back against the checksum, monitor failures and backup age, and retain the app release revision plus PostgreSQL and TimescaleDB versions with the backup. Keep recoverable credentials in the secret manager.

## Replacement-host restore

Use the off-host copy and verify its checksum with `sha256sum -c`. On a replacement host with an empty database volume, use the saved release revision and database image. Configure credentials and start only `db`. Wait for it to become healthy before restoring. Keep the live TLS route pointed away from the replacement during verification.

```sh
prod up -d db
prod exec -T db psql -X -v ON_ERROR_STOP=1 -U trend_buddy -d trend_buddy \
  -c 'CREATE EXTENSION IF NOT EXISTS timescaledb;' \
  -c 'SELECT timescaledb_pre_restore();' &&
prod exec -T db pg_restore -U trend_buddy -d trend_buddy --exit-on-error < "$archive" &&
prod exec -T db psql -X -v ON_ERROR_STOP=1 -U trend_buddy -d trend_buddy \
  -c 'SELECT timescaledb_post_restore();'
```

Use a serial restore. If it fails, investigate and retry into a fresh replacement database. Start the app only after the restore succeeds. Verify both health checks and sign in over TLS. Compare saved backtest inputs and frames, and paper cash, orders, and retained shares with the recorded source state. In the recovery drill, advance an unfinished backtest and check that the earlier frames are preserved. Record the result and recovery time before switching traffic. [TimescaleDB logical backup and restore](https://www.tigerdata.com/docs/deploy/self-hosted/backup-and-restore/logical-backup)
