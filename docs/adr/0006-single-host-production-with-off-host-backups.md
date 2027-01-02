# Run production on one host with off-host backups

**Host layout superseded by [ADR 0011](0011-local-workspace-remote-live-runner.md).**

Run the private Trend Buddy app, its strategy worker for paper and live deployments, and TimescaleDB on one continuously available production host independent of the trader's laptop. Co-locating the services keeps the single-user deployment simple. For live execution, use a static outbound IP registered with Zerodha. Store backups off-host so they remain available if the production host fails.

Before release, restore a backup onto a replacement host with real submissions disabled. Verify that saved backtests, paper accounts, and the live order and reconciliation state are recovered without replaying a broker submission. Use local Docker Compose for development and integration checks.
