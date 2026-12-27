-- The current historical view is independent of publication boundaries.
-- Legacy revisions remain immutable for saved runs and existing import clients.
-- Take write locks in import order without blocking existing readers.
LOCK TABLE instruments, candle_series, snapshot_revisions, snapshot_series,
           snapshot_range_days, historical_candles IN SHARE ROW EXCLUSIVE MODE;

CREATE UNIQUE INDEX candle_series_instrument_series_key ON candle_series (instrument_id, id);

CREATE TABLE backtest_input_pins (
    snapshot_revision_id bigint PRIMARY KEY REFERENCES snapshot_revisions (id),
    calendar_ids jsonb NOT NULL CHECK (jsonb_typeof(calendar_ids) = 'object')
);

CREATE TABLE instrument_history_assignments (
    instrument_id bigint PRIMARY KEY,
    series_id bigint NOT NULL,
    FOREIGN KEY (instrument_id, series_id) REFERENCES candle_series (instrument_id, id)
);

CREATE TABLE historical_series_candles (
    series_id bigint NOT NULL REFERENCES candle_series (id),
    starts_at timestamptz NOT NULL,
    open_price bigint NOT NULL,
    high_price bigint NOT NULL,
    low_price bigint NOT NULL,
    close_price bigint NOT NULL,
    volume bigint NOT NULL CHECK (volume >= 0),
    imported_revision_id bigint,
    PRIMARY KEY (series_id, starts_at),
    FOREIGN KEY (imported_revision_id, series_id)
        REFERENCES snapshot_series (snapshot_revision_id, series_id),
    CHECK (low_price > 0 AND low_price <= LEAST(open_price, close_price)
        AND high_price >= GREATEST(open_price, close_price))
);

CREATE TABLE historical_series_days (
    series_id bigint NOT NULL REFERENCES candle_series (id),
    session_date date NOT NULL,
    starts_at timestamptz,
    ends_at timestamptz,
    breaks int4range[] NOT NULL DEFAULT '{}',
    calendar_id text NOT NULL CHECK (calendar_id <> ''),
    imported_revision_id bigint,
    PRIMARY KEY (series_id, session_date),
    FOREIGN KEY (imported_revision_id, series_id)
        REFERENCES snapshot_series (snapshot_revision_id, series_id),
    CHECK ((starts_at IS NULL AND ends_at IS NULL AND cardinality(breaks) = 0)
        OR (starts_at IS NOT NULL AND ends_at IS NOT NULL AND starts_at < ends_at
            AND (starts_at AT TIME ZONE 'Asia/Kolkata')::date = session_date
            AND (ends_at AT TIME ZONE 'Asia/Kolkata')::date = session_date))
);

INSERT INTO historical_series_candles
    (series_id, starts_at, open_price, high_price, low_price, close_price, volume, imported_revision_id)
SELECT DISTINCT ON (c.series_id, c.starts_at)
       c.series_id, c.starts_at, c.open_price, c.high_price, c.low_price, c.close_price,
       c.volume, c.snapshot_revision_id
FROM historical_candles c
JOIN candle_series s ON s.id = c.series_id
JOIN data_sources d ON d.id = s.data_source_id
WHERE (d.code <> 'recorded-demo' OR s.adjustment_policy <> 'synthetic')
  AND NOT EXISTS (
      SELECT 1 FROM snapshot_archive_publications p
      WHERE p.snapshot_revision_id = c.snapshot_revision_id
  )
ORDER BY c.series_id, c.starts_at, c.snapshot_revision_id DESC;

INSERT INTO historical_series_days
    (series_id, session_date, starts_at, ends_at, breaks, calendar_id, imported_revision_id)
SELECT DISTINCT ON (r.series_id, d.session_date)
       r.series_id, d.session_date, d.starts_at, d.ends_at, d.breaks, r.calendar_id,
       d.snapshot_revision_id
FROM snapshot_range_days d
JOIN snapshot_ranges r USING (snapshot_revision_id)
JOIN candle_series s ON s.id = r.series_id
JOIN data_sources source ON source.id = s.data_source_id
WHERE (source.code <> 'recorded-demo' OR s.adjustment_policy <> 'synthetic')
ORDER BY r.series_id, d.session_date, d.snapshot_revision_id DESC;

CREATE FUNCTION index_historical_import() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    INSERT INTO historical_series_candles
        (series_id, starts_at, open_price, high_price, low_price, close_price, volume, imported_revision_id)
    SELECT DISTINCT ON (c.series_id, c.starts_at)
           c.series_id, c.starts_at, c.open_price, c.high_price, c.low_price, c.close_price,
           c.volume, c.snapshot_revision_id
    FROM inserted_candles c
    JOIN candle_series s ON s.id = c.series_id
    JOIN data_sources d ON d.id = s.data_source_id
    WHERE (d.code <> 'recorded-demo' OR s.adjustment_policy <> 'synthetic')
      AND NOT EXISTS (
          SELECT 1 FROM backtest_input_pins pin WHERE pin.snapshot_revision_id = c.snapshot_revision_id
      )
      AND NOT EXISTS (
          SELECT 1 FROM snapshot_archive_publications p
          WHERE p.snapshot_revision_id = c.snapshot_revision_id
      )
    ORDER BY c.series_id, c.starts_at, c.snapshot_revision_id DESC
    ON CONFLICT (series_id, starts_at) DO UPDATE SET
        open_price = EXCLUDED.open_price, high_price = EXCLUDED.high_price,
        low_price = EXCLUDED.low_price, close_price = EXCLUDED.close_price,
        volume = EXCLUDED.volume, imported_revision_id = EXCLUDED.imported_revision_id
    WHERE historical_series_candles.imported_revision_id < EXCLUDED.imported_revision_id;
    RETURN NULL;
END;
$$;

CREATE FUNCTION index_historical_calendar() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    INSERT INTO historical_series_days
        (series_id, session_date, starts_at, ends_at, breaks, calendar_id, imported_revision_id)
    SELECT DISTINCT ON (r.series_id, d.session_date)
           r.series_id, d.session_date, d.starts_at, d.ends_at, d.breaks, r.calendar_id,
           d.snapshot_revision_id
    FROM inserted_days d
    JOIN snapshot_ranges r USING (snapshot_revision_id)
    JOIN candle_series s ON s.id = r.series_id
    JOIN data_sources source ON source.id = s.data_source_id
    WHERE (source.code <> 'recorded-demo' OR s.adjustment_policy <> 'synthetic')
      AND NOT EXISTS (
          SELECT 1 FROM backtest_input_pins pin WHERE pin.snapshot_revision_id = d.snapshot_revision_id
      )
    ORDER BY r.series_id, d.session_date, d.snapshot_revision_id DESC
    ON CONFLICT (series_id, session_date) DO UPDATE SET
        starts_at = EXCLUDED.starts_at, ends_at = EXCLUDED.ends_at, breaks = EXCLUDED.breaks,
        calendar_id = EXCLUDED.calendar_id, imported_revision_id = EXCLUDED.imported_revision_id
    WHERE historical_series_days.imported_revision_id < EXCLUDED.imported_revision_id;
    RETURN NULL;
END;
$$;

CREATE TRIGGER historical_import_inserted AFTER INSERT ON historical_candles
REFERENCING NEW TABLE AS inserted_candles
FOR EACH STATEMENT EXECUTE FUNCTION index_historical_import();

CREATE TRIGGER historical_calendar_inserted AFTER INSERT ON snapshot_range_days
REFERENCING NEW TABLE AS inserted_days
FOR EACH STATEMENT EXECUTE FUNCTION index_historical_calendar();
