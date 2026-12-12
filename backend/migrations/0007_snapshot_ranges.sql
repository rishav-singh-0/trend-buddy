CREATE TABLE snapshot_ranges (
    snapshot_revision_id bigint PRIMARY KEY,
    series_id bigint NOT NULL,
    calendar_id text NOT NULL CHECK (calendar_id <> ''),
    FOREIGN KEY (snapshot_revision_id, series_id)
        REFERENCES snapshot_series (snapshot_revision_id, series_id)
);

CREATE TABLE snapshot_range_days (
    snapshot_revision_id bigint NOT NULL REFERENCES snapshot_ranges (snapshot_revision_id),
    session_date date NOT NULL,
    -- NULL bounds record a verified closure. A regular day retains its bounds even without candles.
    starts_at timestamptz,
    ends_at timestamptz,
    PRIMARY KEY (snapshot_revision_id, session_date),
    CHECK ((starts_at IS NULL AND ends_at IS NULL) OR (
        starts_at IS NOT NULL AND ends_at IS NOT NULL AND starts_at < ends_at
        AND (starts_at AT TIME ZONE 'Asia/Kolkata')::date = session_date
        AND (ends_at AT TIME ZONE 'Asia/Kolkata')::date = session_date
    ))
);
