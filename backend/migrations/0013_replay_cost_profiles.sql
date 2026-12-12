CREATE TABLE replay_cost_profiles (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    name text NOT NULL UNIQUE CHECK (char_length(name) BETWEEN 1 AND 80),
    charge_paise bigint NOT NULL CHECK (charge_paise BETWEEN 0 AND 1000000),
    slippage_paise bigint NOT NULL CHECK (slippage_paise BETWEEN 0 AND 1000000),
    CHECK (charge_paise > 0 OR slippage_paise > 0)
);

-- Record the identity, name and model on the run. The existing run columns pin the amounts.
ALTER TABLE replay_runs
    ADD COLUMN cost_profile jsonb,
    ADD CONSTRAINT replay_named_cost_profile CHECK (
        cost_profile IS NULL OR (
            jsonb_typeof(cost_profile) = 'object'
            AND engine_version IS NOT DISTINCT FROM 5
            AND charge_paise BETWEEN 0 AND 1000000
            AND slippage_paise BETWEEN 0 AND 1000000
            AND (charge_paise > 0 OR slippage_paise > 0)
        )
    ),
    DROP CONSTRAINT replay_scheduled_bounds,
    ADD CONSTRAINT replay_scheduled_bounds CHECK (
        (calendar_id IS NULL AND session_windows IS NULL AND observed_count IS NULL
            AND stock_pool IS NULL AND end_time - start_time = total_steps * interval '1 minute')
        OR (calendar_id IS NOT NULL AND calendar_id <> ''
            AND session_windows IS NOT NULL AND jsonb_typeof(session_windows) = 'array'
            AND (
                (stock_pool IS NULL AND engine_version IS NOT DISTINCT FROM 2)
                OR (stock_pool IS NOT NULL AND COALESCE(engine_version IN (3, 4), false)
                    AND jsonb_typeof(stock_pool) = 'array' AND jsonb_array_length(stock_pool) >= 2)
                OR (cost_profile IS NOT NULL AND
                    (stock_pool IS NULL OR
                        (jsonb_typeof(stock_pool) = 'array' AND jsonb_array_length(stock_pool) >= 2)))
            )
            AND end_time > start_time
            AND observed_count IS NOT NULL AND observed_count BETWEEN 1 AND total_steps)
    );
