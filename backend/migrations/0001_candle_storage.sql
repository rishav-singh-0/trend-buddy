CREATE EXTENSION IF NOT EXISTS timescaledb;

CREATE TABLE venues (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    code text NOT NULL UNIQUE
);

CREATE TABLE instruments (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    venue_id bigint NOT NULL REFERENCES venues (id),
    symbol text NOT NULL,
    asset_class text NOT NULL,
    currency text NOT NULL,
    tick_size numeric NOT NULL CHECK (tick_size > 0 AND tick_size < 'Infinity'::numeric),
    lot_size bigint NOT NULL CHECK (lot_size > 0),
    UNIQUE (venue_id, symbol, asset_class)
);

CREATE TABLE data_sources (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    code text NOT NULL UNIQUE
);

CREATE TABLE candle_series (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    instrument_id bigint NOT NULL REFERENCES instruments (id),
    data_source_id bigint NOT NULL REFERENCES data_sources (id),
    interval_code text NOT NULL CHECK (interval_code IN ('1m', '5m', '15m', '1h', '1d', '1w')),
    adjustment_policy text NOT NULL,
    price_scale smallint NOT NULL CHECK (price_scale BETWEEN 0 AND 18),
    quantity_scale smallint NOT NULL CHECK (quantity_scale BETWEEN 0 AND 18),
    UNIQUE (instrument_id, data_source_id, interval_code, adjustment_policy)
);

CREATE TABLE snapshot_revisions (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    content_hash bytea NOT NULL UNIQUE CHECK (octet_length(content_hash) = 32),
    created_at timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE snapshot_series (
    snapshot_revision_id bigint NOT NULL REFERENCES snapshot_revisions (id),
    series_id bigint NOT NULL REFERENCES candle_series (id),
    -- Declared coverage is the half-open interval [starts_at, ends_at).
    starts_at timestamptz NOT NULL,
    ends_at timestamptz NOT NULL,
    PRIMARY KEY (snapshot_revision_id, series_id),
    CHECK (starts_at < ends_at)
);

CREATE TABLE historical_candles (
    snapshot_revision_id bigint NOT NULL,
    series_id bigint NOT NULL,
    starts_at timestamptz NOT NULL,
    open_price bigint NOT NULL,
    high_price bigint NOT NULL,
    low_price bigint NOT NULL,
    close_price bigint NOT NULL,
    volume bigint NOT NULL CHECK (volume >= 0),
    PRIMARY KEY (snapshot_revision_id, series_id, starts_at),
    FOREIGN KEY (snapshot_revision_id, series_id)
        REFERENCES snapshot_series (snapshot_revision_id, series_id),
    CHECK (low_price > 0 AND low_price <= LEAST(open_price, close_price)
        AND high_price >= GREATEST(open_price, close_price))
);

CREATE TABLE live_candles (
    series_id bigint NOT NULL REFERENCES candle_series (id),
    starts_at timestamptz NOT NULL,
    open_price bigint NOT NULL,
    high_price bigint NOT NULL,
    low_price bigint NOT NULL,
    close_price bigint NOT NULL,
    volume bigint NOT NULL CHECK (volume >= 0),
    is_closed boolean NOT NULL,
    received_at timestamptz NOT NULL,
    PRIMARY KEY (series_id, starts_at),
    CHECK (low_price > 0 AND low_price <= LEAST(open_price, close_price)
        AND high_price >= GREATEST(open_price, close_price))
);

SELECT create_hypertable('live_candles', by_range('starts_at'), create_default_indexes => false);
