CREATE TABLE broker_portfolio_snapshots (
    broker text NOT NULL,
    broker_account text NOT NULL,
    fetched_at timestamptz NOT NULL,
    holdings jsonb NOT NULL,
    PRIMARY KEY (broker, broker_account)
);
