ALTER TABLE replay_runs
    ADD COLUMN stock_pool jsonb,
    DROP CONSTRAINT replay_scheduled_bounds,
    ADD CONSTRAINT replay_scheduled_bounds CHECK (
        (calendar_id IS NULL AND session_windows IS NULL AND observed_count IS NULL
            AND stock_pool IS NULL AND end_time - start_time = total_steps * interval '1 minute')
        OR (calendar_id IS NOT NULL AND calendar_id <> ''
            AND session_windows IS NOT NULL AND jsonb_typeof(session_windows) = 'array'
            AND (engine_version IS NOT DISTINCT FROM 2 AND stock_pool IS NULL
                OR engine_version IS NOT DISTINCT FROM 3 AND stock_pool IS NOT NULL
                    AND jsonb_typeof(stock_pool) = 'array' AND jsonb_array_length(stock_pool) >= 2)
            AND end_time > start_time
            AND observed_count IS NOT NULL AND observed_count BETWEEN 1 AND total_steps)
    );
