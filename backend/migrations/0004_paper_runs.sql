CREATE TABLE paper_account (
    id boolean PRIMARY KEY DEFAULT true CHECK (id),
    initial_cash_paise bigint NOT NULL CHECK (initial_cash_paise > 0),
    playback jsonb NOT NULL DEFAULT '{"started":false,"interrupted":false,"cursor":0,"latestQuoteTime":null}'::jsonb
);
INSERT INTO paper_account (initial_cash_paise) VALUES (10000000);

CREATE TABLE paper_runs (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    strategy text NOT NULL,
    strategy_active boolean NOT NULL,
    state jsonb NOT NULL,
    updated_at timestamptz NOT NULL DEFAULT clock_timestamp()
);

CREATE UNIQUE INDEX paper_runs_one_active_per_strategy
    ON paper_runs (strategy) WHERE strategy_active;
