ALTER TABLE strategy_presets ADD COLUMN parameters jsonb;
UPDATE strategy_presets
SET parameters = jsonb_build_object('fastPeriod', fast_period, 'slowPeriod', slow_period);
ALTER TABLE strategy_presets
    ALTER COLUMN parameters SET NOT NULL,
    ADD CHECK (jsonb_typeof(parameters) = 'object'),
    DROP COLUMN fast_period,
    DROP COLUMN slow_period;
