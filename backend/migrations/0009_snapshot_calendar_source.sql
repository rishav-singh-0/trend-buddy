-- NULL identifies revisions using the bundled verified calendar.
ALTER TABLE snapshot_ranges
    ADD COLUMN calendar_source text CHECK (octet_length(calendar_source) BETWEEN 1 AND 512);
