# Run production on one host with off-host backups

Run the private Trend Buddy app, its paper worker, and TimescaleDB on one continuously available production host independent of the trader's laptop. Co-locating the services keeps the single-user deployment simple. Store backups off-host so they remain available if the production host fails.

Before release, restore a backup onto a replacement host and verify that saved backtests and paper account state are recovered. Use local Docker Compose for development and integration checks.
