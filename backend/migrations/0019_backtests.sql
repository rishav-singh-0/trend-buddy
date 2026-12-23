CREATE TABLE backtests (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    created_at timestamptz NOT NULL DEFAULT now(),
    status text NOT NULL DEFAULT 'queued' CHECK (status IN ('queued', 'running', 'completed', 'failed')),
    inputs jsonb NOT NULL,
    build text NOT NULL,
    result jsonb,
    error text,
    CHECK ((status = 'completed') = (result IS NOT NULL)),
    CHECK ((status = 'failed') = (error IS NOT NULL))
);

CREATE INDEX backtests_queued ON backtests (id) WHERE status = 'queued';

CREATE TABLE backtest_events (
    run_id bigint NOT NULL REFERENCES backtests (id),
    seq bigint NOT NULL,
    event jsonb NOT NULL,
    PRIMARY KEY (run_id, seq)
);
