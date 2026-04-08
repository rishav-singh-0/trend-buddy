CREATE TABLE IF NOT EXISTS instruments (
    id TEXT PRIMARY KEY,
    symbol TEXT NOT NULL,
    venue TEXT NOT NULL DEFAULT '',
    asset_class TEXT NOT NULL,
    base_currency TEXT NOT NULL DEFAULT '',
    quote_currency TEXT NOT NULL DEFAULT '',
    tick_size TEXT NOT NULL DEFAULT '',
    lot_size TEXT NOT NULL DEFAULT '',
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE IF NOT EXISTS candles (
    instrument_id TEXT NOT NULL,
    timeframe TEXT NOT NULL,
    timestamp TIMESTAMPTZ NOT NULL,
    open TEXT NOT NULL,
    high TEXT NOT NULL,
    low TEXT NOT NULL,
    close TEXT NOT NULL,
    volume TEXT NOT NULL,
    data_class TEXT NOT NULL DEFAULT 'historical',
    source TEXT NOT NULL DEFAULT '',
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (instrument_id, timeframe, timestamp)
);
CREATE INDEX IF NOT EXISTS idx_candles_lookup ON candles (instrument_id, timeframe, timestamp DESC);
CREATE INDEX IF NOT EXISTS idx_candles_data_class ON candles (data_class, timestamp DESC);

CREATE TABLE IF NOT EXISTS orders (
    id TEXT PRIMARY KEY,
    account_id TEXT NOT NULL DEFAULT '',
    strategy_id TEXT NOT NULL DEFAULT '',
    instrument_id TEXT NOT NULL,
    venue TEXT NOT NULL DEFAULT '',
    side TEXT NOT NULL DEFAULT '',
    type TEXT NOT NULL DEFAULT '',
    status TEXT NOT NULL DEFAULT '',
    quantity TEXT NOT NULL DEFAULT '',
    limit_price TEXT NOT NULL DEFAULT '',
    stop_price TEXT NOT NULL DEFAULT '',
    filled_quantity TEXT NOT NULL DEFAULT '',
    average_fill TEXT NOT NULL DEFAULT '',
    submitted_at TIMESTAMPTZ NOT NULL,
    updated_at TIMESTAMPTZ NOT NULL,
    payload_json JSONB NOT NULL DEFAULT '{}'::jsonb
);
CREATE INDEX IF NOT EXISTS idx_orders_account_updated ON orders (account_id, updated_at DESC);
CREATE INDEX IF NOT EXISTS idx_orders_strategy_updated ON orders (strategy_id, updated_at DESC);

CREATE TABLE IF NOT EXISTS fills (
    id TEXT PRIMARY KEY,
    order_id TEXT NOT NULL,
    position_id TEXT NOT NULL DEFAULT '',
    account_id TEXT NOT NULL DEFAULT '',
    strategy_id TEXT NOT NULL DEFAULT '',
    instrument_id TEXT NOT NULL DEFAULT '',
    side TEXT NOT NULL DEFAULT '',
    quantity TEXT NOT NULL DEFAULT '',
    price TEXT NOT NULL DEFAULT '',
    executed_at TIMESTAMPTZ NOT NULL,
    payload_json JSONB NOT NULL DEFAULT '{}'::jsonb
);
CREATE INDEX IF NOT EXISTS idx_fills_order_executed ON fills (order_id, executed_at DESC);
CREATE INDEX IF NOT EXISTS idx_fills_account_executed ON fills (account_id, executed_at DESC);

CREATE TABLE IF NOT EXISTS positions (
    id TEXT PRIMARY KEY,
    account_id TEXT NOT NULL DEFAULT '',
    strategy_id TEXT NOT NULL DEFAULT '',
    instrument_id TEXT NOT NULL,
    direction TEXT NOT NULL DEFAULT '',
    quantity TEXT NOT NULL DEFAULT '',
    average_open TEXT NOT NULL DEFAULT '',
    realized_pnl TEXT NOT NULL DEFAULT '',
    unrealized_pnl TEXT NOT NULL DEFAULT '',
    opened_at TIMESTAMPTZ NOT NULL,
    closed_at TIMESTAMPTZ NULL,
    payload_json JSONB NOT NULL DEFAULT '{}'::jsonb
);
CREATE INDEX IF NOT EXISTS idx_positions_account_opened ON positions (account_id, opened_at DESC);
CREATE INDEX IF NOT EXISTS idx_positions_strategy_opened ON positions (strategy_id, opened_at DESC);

CREATE TABLE IF NOT EXISTS portfolio_snapshots (
    snapshot_id TEXT PRIMARY KEY,
    account_id TEXT NOT NULL,
    equity TEXT NOT NULL DEFAULT '',
    cash TEXT NOT NULL DEFAULT '',
    buying_power TEXT NOT NULL DEFAULT '',
    realized_pnl TEXT NOT NULL DEFAULT '',
    unrealized_pnl TEXT NOT NULL DEFAULT '',
    holdings_json JSONB NOT NULL DEFAULT '[]'::jsonb,
    timestamp TIMESTAMPTZ NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_portfolio_snapshots_account_ts ON portfolio_snapshots (account_id, timestamp DESC);

CREATE TABLE IF NOT EXISTS strategies (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    state TEXT NOT NULL DEFAULT 'draft',
    created_at TIMESTAMPTZ NOT NULL,
    updated_at TIMESTAMPTZ NOT NULL
);

CREATE TABLE IF NOT EXISTS strategy_versions (
    strategy_id TEXT NOT NULL,
    version TEXT NOT NULL,
    state TEXT NOT NULL DEFAULT 'draft',
    instrument_ids_json JSONB NOT NULL DEFAULT '[]'::jsonb,
    indicator_refs_json JSONB NOT NULL DEFAULT '[]'::jsonb,
    parameters_json JSONB NOT NULL DEFAULT '{}'::jsonb,
    created_at TIMESTAMPTZ NOT NULL,
    PRIMARY KEY (strategy_id, version)
);
CREATE INDEX IF NOT EXISTS idx_strategy_versions_lookup ON strategy_versions (strategy_id, created_at DESC);

CREATE TABLE IF NOT EXISTS backtest_runs (
    run_id TEXT PRIMARY KEY,
    strategy_id TEXT NOT NULL,
    instrument_id TEXT NOT NULL,
    timeframe TEXT NOT NULL,
    start_time TIMESTAMPTZ NOT NULL,
    end_time TIMESTAMPTZ NOT NULL,
    initial_capital TEXT NOT NULL DEFAULT '',
    fees TEXT NOT NULL DEFAULT '',
    slippage TEXT NOT NULL DEFAULT '',
    parameters_json JSONB NOT NULL DEFAULT '{}'::jsonb,
    summary_json JSONB NOT NULL DEFAULT '{}'::jsonb,
    created_at TIMESTAMPTZ NOT NULL,
    updated_at TIMESTAMPTZ NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_backtest_runs_strategy_created ON backtest_runs (strategy_id, created_at DESC);
CREATE INDEX IF NOT EXISTS idx_backtest_runs_instrument_created ON backtest_runs (instrument_id, created_at DESC);

CREATE TABLE IF NOT EXISTS backtest_fills (
    run_id TEXT NOT NULL,
    fill_id TEXT NOT NULL,
    executed_at TIMESTAMPTZ NOT NULL,
    fill_json JSONB NOT NULL DEFAULT '{}'::jsonb,
    PRIMARY KEY (run_id, fill_id)
);
CREATE INDEX IF NOT EXISTS idx_backtest_fills_run_executed ON backtest_fills (run_id, executed_at DESC);

CREATE TABLE IF NOT EXISTS backtest_equity_points (
    run_id TEXT NOT NULL,
    timestamp TIMESTAMPTZ NOT NULL,
    equity TEXT NOT NULL DEFAULT '',
    PRIMARY KEY (run_id, timestamp)
);
CREATE INDEX IF NOT EXISTS idx_backtest_equity_points_run_ts ON backtest_equity_points (run_id, timestamp ASC);

CREATE TABLE IF NOT EXISTS live_runs (
    id TEXT PRIMARY KEY,
    strategy_id TEXT NOT NULL,
    instrument_id TEXT NOT NULL,
    status TEXT NOT NULL,
    started_at TIMESTAMPTZ NOT NULL,
    updated_at TIMESTAMPTZ NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_live_runs_strategy_updated ON live_runs (strategy_id, updated_at DESC);
CREATE INDEX IF NOT EXISTS idx_live_runs_status_updated ON live_runs (status, updated_at DESC);

CREATE TABLE IF NOT EXISTS live_run_logs (
    run_id TEXT NOT NULL,
    log_id TEXT NOT NULL,
    level TEXT NOT NULL DEFAULT '',
    message TEXT NOT NULL DEFAULT '',
    fields_json JSONB NOT NULL DEFAULT '{}'::jsonb,
    logged_at TIMESTAMPTZ NOT NULL,
    PRIMARY KEY (run_id, log_id)
);
CREATE INDEX IF NOT EXISTS idx_live_run_logs_run_logged ON live_run_logs (run_id, logged_at DESC);

CREATE TABLE IF NOT EXISTS analytics_snapshots (
    snapshot_id TEXT PRIMARY KEY,
    account_id TEXT NOT NULL DEFAULT '',
    strategy_id TEXT NOT NULL DEFAULT '',
    snapshot_type TEXT NOT NULL,
    payload_json JSONB NOT NULL DEFAULT '{}'::jsonb,
    captured_at TIMESTAMPTZ NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_analytics_snapshots_account_captured ON analytics_snapshots (account_id, captured_at DESC);
CREATE INDEX IF NOT EXISTS idx_analytics_snapshots_type_captured ON analytics_snapshots (snapshot_type, captured_at DESC);
