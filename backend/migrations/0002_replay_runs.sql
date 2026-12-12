CREATE TABLE replay_runs (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    snapshot_revision_id bigint NOT NULL,
    series_id bigint NOT NULL,
    start_time timestamptz NOT NULL,
    end_time timestamptz NOT NULL,
    strategy text NOT NULL,
    fast_period smallint NOT NULL CHECK (fast_period > 0),
    slow_period smallint NOT NULL CHECK (slow_period > fast_period),
    initial_cash_paise bigint NOT NULL CHECK (initial_cash_paise > 0),
    charge_paise bigint NOT NULL CHECK (charge_paise >= 0),
    slippage_paise bigint NOT NULL CHECK (slippage_paise >= 0),
    total_steps smallint NOT NULL CHECK (total_steps > 0),
    cursor smallint NOT NULL DEFAULT 0 CHECK (cursor >= 0 AND cursor <= total_steps),
    FOREIGN KEY (snapshot_revision_id, series_id)
        REFERENCES snapshot_series (snapshot_revision_id, series_id),
    CHECK (end_time - start_time = total_steps * interval '1 minute')
);

CREATE UNIQUE INDEX replay_one_active_run ON replay_runs ((true))
    WHERE cursor < total_steps;

CREATE TABLE replay_steps (
    run_id bigint NOT NULL REFERENCES replay_runs (id),
    step_number smallint NOT NULL CHECK (step_number > 0),
    frame jsonb NOT NULL CHECK (jsonb_typeof(frame) = 'object'),
    PRIMARY KEY (run_id, step_number)
);
