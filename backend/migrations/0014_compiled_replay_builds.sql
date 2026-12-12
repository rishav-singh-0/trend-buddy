CREATE TABLE replay_worker_artifacts (
    checksum text PRIMARY KEY CHECK (checksum ~ '^[0-9a-f]{64}$'),
    executable bytea NOT NULL,
    metadata jsonb NOT NULL,
    cargo_lock text NOT NULL
);

-- A run keeps its identity even when its retained executable needs restoring.
ALTER TABLE replay_runs ADD COLUMN compiled_build jsonb;
