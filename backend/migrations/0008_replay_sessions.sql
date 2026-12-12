ALTER TABLE replay_runs
    DROP CONSTRAINT replay_runs_check2,
    ADD COLUMN calendar_id text,
    ADD COLUMN session_windows jsonb,
    ADD COLUMN observed_count smallint,
    ADD CONSTRAINT replay_scheduled_bounds CHECK (
        (calendar_id IS NULL AND session_windows IS NULL AND observed_count IS NULL
            AND end_time - start_time = total_steps * interval '1 minute')
        OR (calendar_id IS NOT NULL AND calendar_id <> ''
            AND session_windows IS NOT NULL AND jsonb_typeof(session_windows) = 'array'
            AND engine_version IS NOT DISTINCT FROM 2 AND end_time > start_time
            AND observed_count IS NOT NULL AND observed_count BETWEEN 1 AND total_steps)
    );
