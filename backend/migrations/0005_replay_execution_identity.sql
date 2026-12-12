-- NULL identifies the previous format. Its committed frames are checked before pinning inputs.
ALTER TABLE replay_runs
    ADD COLUMN engine_version smallint,
    ADD COLUMN candle_fingerprint bytea,
    ADD CONSTRAINT replay_execution_identity CHECK (
        (engine_version IS NULL AND candle_fingerprint IS NULL)
        OR (engine_version IS NOT NULL AND engine_version > 0
            AND candle_fingerprint IS NOT NULL AND octet_length(candle_fingerprint) = 32)
    );
