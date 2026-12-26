-- Keep the trading date and its outer bounds; breaks are half-open minute offsets from the open.
ALTER TABLE snapshot_range_days
    ADD COLUMN breaks int4range[] NOT NULL DEFAULT '{}',
    ADD CHECK (starts_at IS NOT NULL OR cardinality(breaks) = 0);

CREATE TABLE snapshot_archive_publications (
    snapshot_revision_id bigint PRIMARY KEY REFERENCES snapshot_revisions (id),
    archive_revision_id bigint NOT NULL REFERENCES snapshot_revisions (id),
    exclusions jsonb NOT NULL CHECK (jsonb_typeof(exclusions) = 'object')
);
