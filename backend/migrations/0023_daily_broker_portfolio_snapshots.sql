ALTER TABLE broker_portfolio_snapshots
    ADD COLUMN snapshot_date date GENERATED ALWAYS AS ((fetched_at AT TIME ZONE 'Asia/Kolkata')::date) STORED;

-- Kite Connect and Kite CLI are two ways to read the same Zerodha account.
DELETE FROM broker_portfolio_snapshots AS snapshot
USING broker_portfolio_snapshots AS newer
WHERE snapshot.broker_account = newer.broker_account
    AND snapshot.snapshot_date = newer.snapshot_date
    AND (snapshot.fetched_at, snapshot.broker) < (newer.fetched_at, newer.broker);

ALTER TABLE broker_portfolio_snapshots
    DROP CONSTRAINT broker_portfolio_snapshots_pkey,
    ADD PRIMARY KEY (broker_account, snapshot_date);
