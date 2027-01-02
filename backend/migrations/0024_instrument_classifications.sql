CREATE TABLE instrument_symbols (
    exchange text NOT NULL,
    symbol text NOT NULL,
    isin text CHECK (isin ~ '^[A-Z]{2}[A-Z0-9]{9}[0-9]$'),
    next_lookup_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (exchange, symbol)
);

CREATE INDEX instrument_symbols_isin ON instrument_symbols (isin);

CREATE TABLE instrument_classifications (
    isin text PRIMARY KEY CHECK (isin ~ '^[A-Z]{2}[A-Z0-9]{9}[0-9]$'),
    asset text CHECK (asset IN ('equity', 'debt', 'fund', 'cash')),
    cap text CHECK (cap IN ('Large cap', 'Mid cap', 'Small cap')),
    sector text,
    updated_at timestamptz NOT NULL DEFAULT now()
);

CREATE FUNCTION discover_registered_instrument() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    INSERT INTO instrument_symbols (exchange, symbol)
    SELECT upper(code), upper(NEW.symbol) FROM venues WHERE id = NEW.venue_id
    ON CONFLICT DO NOTHING;
    RETURN NEW;
END $$;

CREATE FUNCTION discover_paper_run_instrument() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    INSERT INTO instrument_symbols (exchange, symbol)
    VALUES ('NSE', split_part(NEW.state #>> '{view,instrument}', '.', 1))
    ON CONFLICT DO NOTHING;
    RETURN NEW;
END $$;

CREATE TRIGGER discover_paper_run_instrument
AFTER UPDATE OF state ON paper_runs
FOR EACH ROW WHEN (
    (NEW.state #>> '{view,instrument}') ~ '^[A-Z0-9&-]+\.NSE$'
    AND (NEW.state #>> '{view,instrument}') IS DISTINCT FROM (OLD.state #>> '{view,instrument}')
)
EXECUTE FUNCTION discover_paper_run_instrument();

INSERT INTO instrument_symbols (exchange, symbol)
SELECT DISTINCT 'NSE', split_part(state #>> '{view,instrument}', '.', 1)
FROM paper_runs WHERE (state #>> '{view,instrument}') ~ '^[A-Z0-9&-]+\.NSE$'
ON CONFLICT DO NOTHING;

CREATE TRIGGER discover_registered_instrument
AFTER INSERT ON instruments
FOR EACH ROW EXECUTE FUNCTION discover_registered_instrument();

INSERT INTO instrument_symbols (exchange, symbol)
SELECT DISTINCT upper(venue.code), upper(instrument.symbol)
FROM instruments instrument JOIN venues venue ON venue.id = instrument.venue_id
ON CONFLICT DO NOTHING;

CREATE FUNCTION discover_holding_symbols(rows jsonb) RETURNS void LANGUAGE sql AS $$
    INSERT INTO instrument_symbols (exchange, symbol, isin)
    SELECT DISTINCT ON (exchange, symbol) exchange, symbol, isin
    FROM (
        SELECT upper(btrim(row->>'exchange')) AS exchange,
               upper(btrim(row->>'symbol')) AS symbol,
               substring(upper(btrim(row->>'isin')) from '^[A-Z]{2}[A-Z0-9]{9}[0-9]$') AS isin
        FROM jsonb_array_elements(rows) AS row
    ) AS holdings
    WHERE exchange <> '' AND symbol <> ''
    ORDER BY exchange, symbol, isin NULLS LAST
    ON CONFLICT (exchange, symbol) DO UPDATE
    SET isin = EXCLUDED.isin, next_lookup_at = now()
    WHERE EXCLUDED.isin IS NOT NULL AND instrument_symbols.isin IS DISTINCT FROM EXCLUDED.isin
$$;

CREATE FUNCTION discover_snapshot_instruments() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    PERFORM discover_holding_symbols(NEW.holdings);
    RETURN NEW;
END $$;

CREATE TRIGGER discover_snapshot_instruments
AFTER INSERT OR UPDATE ON broker_portfolio_snapshots
FOR EACH ROW EXECUTE FUNCTION discover_snapshot_instruments();

-- Apply older observations first so a newer known identifier takes precedence.
DO $$
DECLARE snapshot record;
BEGIN
    FOR snapshot IN SELECT holdings FROM broker_portfolio_snapshots ORDER BY fetched_at, broker_account LOOP
        PERFORM discover_holding_symbols(snapshot.holdings);
    END LOOP;
END $$;
