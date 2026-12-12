ALTER TABLE replay_cost_profiles
    ADD COLUMN buy_charge_paise bigint CHECK (buy_charge_paise BETWEEN 0 AND 1000000),
    ADD COLUMN sell_charge_paise bigint CHECK (sell_charge_paise BETWEEN 0 AND 1000000),
    DROP CONSTRAINT replay_cost_profiles_check,
    ADD CONSTRAINT replay_positive_profile_cost CHECK (
        (buy_charge_paise IS NULL AND sell_charge_paise IS NULL
            AND (charge_paise > 0 OR slippage_paise > 0))
        OR (buy_charge_paise IS NOT NULL AND sell_charge_paise IS NOT NULL AND charge_paise = 0
            AND (buy_charge_paise > 0 OR sell_charge_paise > 0 OR slippage_paise > 0))
    );

-- Broker parameters live on the run so resuming never requires a profile lookup.
ALTER TABLE replay_runs
    DROP CONSTRAINT replay_named_cost_profile,
    ADD CONSTRAINT replay_named_cost_profile CHECK (
        cost_profile IS NULL OR (
            jsonb_typeof(cost_profile) = 'object'
            AND charge_paise BETWEEN 0 AND 1000000
            AND slippage_paise BETWEEN 0 AND 1000000
            AND (
                (engine_version IS NOT DISTINCT FROM 5 AND NOT (cost_profile ? 'broker')
                    AND (charge_paise > 0 OR slippage_paise > 0))
                OR (engine_version IS NOT DISTINCT FROM 6 AND charge_paise = 0
                    AND COALESCE(jsonb_typeof(cost_profile -> 'broker') = 'object', false))
            )
        )
    );
