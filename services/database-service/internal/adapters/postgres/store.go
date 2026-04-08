package postgres

import (
	"context"
	"database/sql"
	"encoding/json"
	"fmt"
	"log"
	"strings"
	"time"

	databasev1 "trend-buddy/packages/go/clients/databasev1/trendbuddy/database/v1"
	"trend-buddy/services/database-service/internal/ports"

	_ "github.com/jackc/pgx/v5/stdlib"
	"google.golang.org/protobuf/encoding/protojson"
	"google.golang.org/protobuf/proto"
	"google.golang.org/protobuf/types/known/structpb"
	"google.golang.org/protobuf/types/known/timestamppb"
)

type Repository struct {
	db *sql.DB
}

func New(dsn string) (*Repository, error) {
	db, err := sql.Open("pgx", dsn)
	if err != nil {
		return nil, fmt.Errorf("open postgres connection: %w", err)
	}

	db.SetConnMaxIdleTime(5 * time.Minute)
	db.SetConnMaxLifetime(30 * time.Minute)
	db.SetMaxOpenConns(12)
	db.SetMaxIdleConns(6)

	return &Repository{db: db}, nil
}

func (r *Repository) Close() error {
	log.Printf("disconnected from postgres database")
	return r.db.Close()
}

func (r *Repository) Health(ctx context.Context) map[string]string {
	timeoutCtx, cancel := context.WithTimeout(ctx, 1*time.Second)
	defer cancel()

	stats := make(map[string]string)
	if err := r.db.PingContext(timeoutCtx); err != nil {
		stats["status"] = "down"
		stats["error"] = fmt.Sprintf("db down: %v", err)
		return stats
	}

	dbStats := r.db.Stats()
	stats["status"] = "up"
	stats["message"] = "database connection is healthy"
	stats["open_connections"] = fmt.Sprintf("%d", dbStats.OpenConnections)
	stats["in_use"] = fmt.Sprintf("%d", dbStats.InUse)
	stats["idle"] = fmt.Sprintf("%d", dbStats.Idle)
	stats["wait_count"] = fmt.Sprintf("%d", dbStats.WaitCount)
	stats["wait_duration"] = dbStats.WaitDuration.String()
	stats["max_idle_closed"] = fmt.Sprintf("%d", dbStats.MaxIdleClosed)
	stats["max_lifetime_closed"] = fmt.Sprintf("%d", dbStats.MaxLifetimeClosed)
	return stats
}

func (r *Repository) UpsertInstrument(ctx context.Context, instrument *databasev1.Instrument) (*databasev1.Instrument, error) {
	_, err := r.db.ExecContext(ctx, `
		INSERT INTO instruments (
			id, symbol, venue, asset_class, base_currency, quote_currency, tick_size, lot_size, updated_at
		) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, NOW())
		ON CONFLICT (id) DO UPDATE SET
			symbol = EXCLUDED.symbol,
			venue = EXCLUDED.venue,
			asset_class = EXCLUDED.asset_class,
			base_currency = EXCLUDED.base_currency,
			quote_currency = EXCLUDED.quote_currency,
			tick_size = EXCLUDED.tick_size,
			lot_size = EXCLUDED.lot_size,
			updated_at = NOW()
	`, instrument.Id, instrument.Symbol, instrument.Venue, instrument.AssetClass, instrument.BaseCurrency, instrument.QuoteCurrency, instrument.TickSize, instrument.LotSize)
	if err != nil {
		return nil, err
	}
	return instrument, nil
}

func (r *Repository) UpsertCandles(ctx context.Context, candles []*databasev1.Candle) ([]*databasev1.Candle, error) {
	tx, err := r.db.BeginTx(ctx, nil)
	if err != nil {
		return nil, err
	}
	defer txRollback(tx)

	for _, candle := range candles {
		if _, execErr := tx.ExecContext(ctx, `
			INSERT INTO candles (
				instrument_id, timeframe, timestamp, open, high, low, close, volume, data_class, source, updated_at
			) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, NOW())
			ON CONFLICT (instrument_id, timeframe, timestamp) DO UPDATE SET
				open = EXCLUDED.open,
				high = EXCLUDED.high,
				low = EXCLUDED.low,
				close = EXCLUDED.close,
				volume = EXCLUDED.volume,
				data_class = EXCLUDED.data_class,
				source = EXCLUDED.source,
				updated_at = NOW()
		`, candle.InstrumentId, candle.Timeframe, candle.Timestamp.AsTime(), candle.Open, candle.High, candle.Low, candle.Close, candle.Volume, candle.DataClass, candle.Source); execErr != nil {
			return nil, execErr
		}
	}

	if err = tx.Commit(); err != nil {
		return nil, err
	}
	return candles, nil
}

func (r *Repository) ListCandles(ctx context.Context, req *databasev1.ListCandlesRequest) ([]*databasev1.Candle, error) {
	query := `
		SELECT instrument_id, timeframe, timestamp, open, high, low, close, volume, data_class, source
		FROM candles
		WHERE instrument_id = $1 AND timeframe = $2
	`
	args := []any{req.InstrumentId, req.Timeframe}
	index := 3
	if req.StartTime != nil {
		query += fmt.Sprintf(" AND timestamp >= $%d", index)
		args = append(args, req.StartTime.AsTime())
		index++
	}
	if req.EndTime != nil {
		query += fmt.Sprintf(" AND timestamp <= $%d", index)
		args = append(args, req.EndTime.AsTime())
		index++
	}
	query += fmt.Sprintf(" ORDER BY timestamp ASC LIMIT $%d", index)
	args = append(args, req.Limit)

	rows, err := r.db.QueryContext(ctx, query, args...)
	if err != nil {
		return nil, err
	}
	defer rows.Close()

	var candles []*databasev1.Candle
	for rows.Next() {
		var (
			instrumentID string
			timeframe    string
			ts           time.Time
			open         string
			high         string
			low          string
			closeValue   string
			volume       string
			dataClass    string
			source       string
		)
		if err = rows.Scan(&instrumentID, &timeframe, &ts, &open, &high, &low, &closeValue, &volume, &dataClass, &source); err != nil {
			return nil, err
		}
		candles = append(candles, &databasev1.Candle{
			InstrumentId: instrumentID,
			Timeframe:    timeframe,
			Timestamp:    timestamppb.New(ts),
			Open:         open,
			High:         high,
			Low:          low,
			Close:        closeValue,
			Volume:       volume,
			DataClass:    dataClass,
			Source:       source,
		})
	}
	return candles, rows.Err()
}

func (r *Repository) GetLatestCandle(ctx context.Context, req *databasev1.GetLatestCandleRequest) (*databasev1.Candle, error) {
	row := r.db.QueryRowContext(ctx, `
		SELECT instrument_id, timeframe, timestamp, open, high, low, close, volume, data_class, source
		FROM candles
		WHERE instrument_id = $1 AND timeframe = $2
		ORDER BY timestamp DESC
		LIMIT 1
	`, req.InstrumentId, req.Timeframe)
	var (
		instrumentID string
		timeframe    string
		ts           time.Time
		open         string
		high         string
		low          string
		closeValue   string
		volume       string
		dataClass    string
		source       string
	)
	if err := row.Scan(&instrumentID, &timeframe, &ts, &open, &high, &low, &closeValue, &volume, &dataClass, &source); err != nil {
		return nil, err
	}
	return &databasev1.Candle{
		InstrumentId: instrumentID,
		Timeframe:    timeframe,
		Timestamp:    timestamppb.New(ts),
		Open:         open,
		High:         high,
		Low:          low,
		Close:        closeValue,
		Volume:       volume,
		DataClass:    dataClass,
		Source:       source,
	}, nil
}

func (r *Repository) UpsertOrder(ctx context.Context, order *databasev1.Order) (*databasev1.Order, error) {
	payload, err := marshalProto(order)
	if err != nil {
		return nil, err
	}
	_, err = r.db.ExecContext(ctx, `
		INSERT INTO orders (
			id, account_id, strategy_id, instrument_id, venue, side, type, status, quantity,
			limit_price, stop_price, filled_quantity, average_fill, submitted_at, updated_at, payload_json
		) VALUES (
			$1, $2, $3, $4, $5, $6, $7, $8, $9,
			$10, $11, $12, $13, $14, $15, $16
		)
		ON CONFLICT (id) DO UPDATE SET
			account_id = EXCLUDED.account_id,
			strategy_id = EXCLUDED.strategy_id,
			instrument_id = EXCLUDED.instrument_id,
			venue = EXCLUDED.venue,
			side = EXCLUDED.side,
			type = EXCLUDED.type,
			status = EXCLUDED.status,
			quantity = EXCLUDED.quantity,
			limit_price = EXCLUDED.limit_price,
			stop_price = EXCLUDED.stop_price,
			filled_quantity = EXCLUDED.filled_quantity,
			average_fill = EXCLUDED.average_fill,
			submitted_at = EXCLUDED.submitted_at,
			updated_at = EXCLUDED.updated_at,
			payload_json = EXCLUDED.payload_json
	`, order.Id, order.AccountId, order.StrategyId, order.InstrumentId, order.Venue, order.Side, order.Type, order.Status, order.Quantity, order.LimitPrice, order.StopPrice, order.FilledQuantity, order.AverageFill, tsOrZero(order.SubmittedAt), tsOrZero(order.UpdatedAt), payload)
	return order, err
}

func (r *Repository) AppendFill(ctx context.Context, fill *databasev1.Fill) (*databasev1.Fill, error) {
	payload, err := marshalProto(fill)
	if err != nil {
		return nil, err
	}
	_, err = r.db.ExecContext(ctx, `
		INSERT INTO fills (
			id, order_id, position_id, account_id, strategy_id, instrument_id, side, quantity, price, executed_at, payload_json
		) VALUES (
			$1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11
		)
		ON CONFLICT (id) DO UPDATE SET
			order_id = EXCLUDED.order_id,
			position_id = EXCLUDED.position_id,
			account_id = EXCLUDED.account_id,
			strategy_id = EXCLUDED.strategy_id,
			instrument_id = EXCLUDED.instrument_id,
			side = EXCLUDED.side,
			quantity = EXCLUDED.quantity,
			price = EXCLUDED.price,
			executed_at = EXCLUDED.executed_at,
			payload_json = EXCLUDED.payload_json
	`, fill.Id, fill.OrderId, fill.PositionId, fill.AccountId, fill.StrategyId, fill.InstrumentId, fill.Side, fill.Quantity, fill.Price, tsOrZero(fill.ExecutedAt), payload)
	return fill, err
}

func (r *Repository) UpsertPosition(ctx context.Context, position *databasev1.Position) (*databasev1.Position, error) {
	payload, err := marshalProto(position)
	if err != nil {
		return nil, err
	}
	_, err = r.db.ExecContext(ctx, `
		INSERT INTO positions (
			id, account_id, strategy_id, instrument_id, direction, quantity,
			average_open, realized_pnl, unrealized_pnl, opened_at, closed_at, payload_json
		) VALUES (
			$1, $2, $3, $4, $5, $6,
			$7, $8, $9, $10, $11, $12
		)
		ON CONFLICT (id) DO UPDATE SET
			account_id = EXCLUDED.account_id,
			strategy_id = EXCLUDED.strategy_id,
			instrument_id = EXCLUDED.instrument_id,
			direction = EXCLUDED.direction,
			quantity = EXCLUDED.quantity,
			average_open = EXCLUDED.average_open,
			realized_pnl = EXCLUDED.realized_pnl,
			unrealized_pnl = EXCLUDED.unrealized_pnl,
			opened_at = EXCLUDED.opened_at,
			closed_at = EXCLUDED.closed_at,
			payload_json = EXCLUDED.payload_json
	`, position.Id, position.AccountId, position.StrategyId, position.InstrumentId, position.Direction, position.Quantity, position.AverageOpen, position.RealizedPnl, position.UnrealizedPnl, tsOrZero(position.OpenedAt), nullableTimestamp(position.ClosedAt), payload)
	return position, err
}

func (r *Repository) UpsertPortfolioSnapshot(ctx context.Context, snapshot *databasev1.PortfolioSnapshot) (*databasev1.PortfolioSnapshot, error) {
	holdingsJSON, err := json.Marshal(snapshot.Holdings)
	if err != nil {
		return nil, err
	}
	_, err = r.db.ExecContext(ctx, `
		INSERT INTO portfolio_snapshots (
			snapshot_id, account_id, equity, cash, buying_power, realized_pnl, unrealized_pnl, holdings_json, timestamp
		) VALUES (
			$1, $2, $3, $4, $5, $6, $7, $8, $9
		)
		ON CONFLICT (snapshot_id) DO UPDATE SET
			account_id = EXCLUDED.account_id,
			equity = EXCLUDED.equity,
			cash = EXCLUDED.cash,
			buying_power = EXCLUDED.buying_power,
			realized_pnl = EXCLUDED.realized_pnl,
			unrealized_pnl = EXCLUDED.unrealized_pnl,
			holdings_json = EXCLUDED.holdings_json,
			timestamp = EXCLUDED.timestamp
	`, snapshot.SnapshotId, snapshot.AccountId, snapshot.Equity, snapshot.Cash, snapshot.BuyingPower, snapshot.RealizedPnl, snapshot.UnrealizedPnl, holdingsJSON, tsOrZero(snapshot.Timestamp))
	return snapshot, err
}

func (r *Repository) ListOrders(ctx context.Context, req *databasev1.ListOrdersRequest) ([]*databasev1.Order, error) {
	rows, err := r.queryPayloadRows(ctx, `
		SELECT payload_json
		FROM orders
	`, []filterClause{
		{column: "account_id", value: req.AccountId},
		{column: "strategy_id", value: req.StrategyId},
		{column: "instrument_id", value: req.InstrumentId},
		{column: "status", value: req.Status},
	}, "updated_at DESC", req.Limit)
	if err != nil {
		return nil, err
	}
	defer rows.Close()

	var orders []*databasev1.Order
	for rows.Next() {
		order := &databasev1.Order{}
		if err = scanPayload(rows, order); err != nil {
			return nil, err
		}
		orders = append(orders, order)
	}
	return orders, rows.Err()
}

func (r *Repository) ListFills(ctx context.Context, req *databasev1.ListFillsRequest) ([]*databasev1.Fill, error) {
	rows, err := r.queryPayloadRows(ctx, `
		SELECT payload_json
		FROM fills
	`, []filterClause{
		{column: "account_id", value: req.AccountId},
		{column: "strategy_id", value: req.StrategyId},
		{column: "order_id", value: req.OrderId},
	}, "executed_at DESC", req.Limit)
	if err != nil {
		return nil, err
	}
	defer rows.Close()

	var fills []*databasev1.Fill
	for rows.Next() {
		fill := &databasev1.Fill{}
		if err = scanPayload(rows, fill); err != nil {
			return nil, err
		}
		fills = append(fills, fill)
	}
	return fills, rows.Err()
}

func (r *Repository) ListPositions(ctx context.Context, req *databasev1.ListPositionsRequest) ([]*databasev1.Position, error) {
	rows, err := r.queryPayloadRows(ctx, `
		SELECT payload_json
		FROM positions
	`, []filterClause{
		{column: "account_id", value: req.AccountId},
		{column: "strategy_id", value: req.StrategyId},
		{column: "instrument_id", value: req.InstrumentId},
	}, "opened_at DESC", req.Limit)
	if err != nil {
		return nil, err
	}
	defer rows.Close()

	var positions []*databasev1.Position
	for rows.Next() {
		position := &databasev1.Position{}
		if err = scanPayload(rows, position); err != nil {
			return nil, err
		}
		positions = append(positions, position)
	}
	return positions, rows.Err()
}

func (r *Repository) UpsertStrategy(ctx context.Context, strategyMsg *databasev1.Strategy) (*databasev1.Strategy, error) {
	_, err := r.db.ExecContext(ctx, `
		INSERT INTO strategies (id, name, state, created_at, updated_at)
		VALUES ($1, $2, $3, $4, $5)
		ON CONFLICT (id) DO UPDATE SET
			name = EXCLUDED.name,
			state = EXCLUDED.state,
			updated_at = EXCLUDED.updated_at
	`, strategyMsg.Id, strategyMsg.Name, strategyMsg.State, tsOrNow(strategyMsg.CreatedAt), tsOrNow(strategyMsg.UpdatedAt))
	return strategyMsg, err
}

func (r *Repository) CreateStrategyVersion(ctx context.Context, version *databasev1.StrategyVersion) (*databasev1.StrategyVersion, error) {
	instrumentIDs, err := json.Marshal(version.InstrumentIds)
	if err != nil {
		return nil, err
	}
	indicatorRefs, err := json.Marshal(version.IndicatorRefs)
	if err != nil {
		return nil, err
	}
	parameters, err := marshalStruct(version.Parameters)
	if err != nil {
		return nil, err
	}
	_, err = r.db.ExecContext(ctx, `
		INSERT INTO strategy_versions (
			strategy_id, version, state, instrument_ids_json, indicator_refs_json, parameters_json, created_at
		) VALUES ($1, $2, $3, $4, $5, $6, $7)
	`, version.StrategyId, version.Version, version.State, instrumentIDs, indicatorRefs, parameters, tsOrNow(version.CreatedAt))
	return version, err
}

func (r *Repository) GetStrategyVersion(ctx context.Context, req *databasev1.GetStrategyVersionRequest) (*databasev1.StrategyVersion, error) {
	row := r.db.QueryRowContext(ctx, `
		SELECT strategy_id, version, state, instrument_ids_json, indicator_refs_json, parameters_json, created_at
		FROM strategy_versions
		WHERE strategy_id = $1 AND version = $2
	`, req.StrategyId, req.Version)
	return scanStrategyVersion(row)
}

func (r *Repository) GetLatestStrategyVersion(ctx context.Context, req *databasev1.GetLatestStrategyVersionRequest) (*databasev1.StrategyVersion, error) {
	row := r.db.QueryRowContext(ctx, `
		SELECT strategy_id, version, state, instrument_ids_json, indicator_refs_json, parameters_json, created_at
		FROM strategy_versions
		WHERE strategy_id = $1
		ORDER BY created_at DESC, version DESC
		LIMIT 1
	`, req.StrategyId)
	return scanStrategyVersion(row)
}

func (r *Repository) ListStrategies(ctx context.Context, req *databasev1.ListStrategiesRequest) ([]*databasev1.Strategy, error) {
	query := `
		SELECT id, name, state, created_at, updated_at
		FROM strategies
	`
	args := make([]any, 0, 2)
	if strings.TrimSpace(req.State) != "" {
		query += " WHERE state = $1"
		args = append(args, req.State)
	}
	query += fmt.Sprintf(" ORDER BY updated_at DESC LIMIT $%d", len(args)+1)
	args = append(args, req.Limit)

	rows, err := r.db.QueryContext(ctx, query, args...)
	if err != nil {
		return nil, err
	}
	defer rows.Close()

	var strategies []*databasev1.Strategy
	for rows.Next() {
		var (
			id        string
			name      string
			state     string
			createdAt time.Time
			updatedAt time.Time
		)
		if err = rows.Scan(&id, &name, &state, &createdAt, &updatedAt); err != nil {
			return nil, err
		}
		strategies = append(strategies, &databasev1.Strategy{
			Id:        id,
			Name:      name,
			State:     state,
			CreatedAt: timestamppb.New(createdAt),
			UpdatedAt: timestamppb.New(updatedAt),
		})
	}
	return strategies, rows.Err()
}

func (r *Repository) CreateBacktestRun(ctx context.Context, run *databasev1.BacktestRun) (*databasev1.BacktestRun, error) {
	parameters, err := marshalStruct(run.Parameters)
	if err != nil {
		return nil, err
	}
	summary, err := marshalProto(run.Summary)
	if err != nil {
		return nil, err
	}
	_, err = r.db.ExecContext(ctx, `
		INSERT INTO backtest_runs (
			run_id, strategy_id, instrument_id, timeframe, start_time, end_time,
			initial_capital, fees, slippage, parameters_json, summary_json, created_at, updated_at
		) VALUES (
			$1, $2, $3, $4, $5, $6,
			$7, $8, $9, $10, $11, $12, $13
		)
		ON CONFLICT (run_id) DO UPDATE SET
			strategy_id = EXCLUDED.strategy_id,
			instrument_id = EXCLUDED.instrument_id,
			timeframe = EXCLUDED.timeframe,
			start_time = EXCLUDED.start_time,
			end_time = EXCLUDED.end_time,
			initial_capital = EXCLUDED.initial_capital,
			fees = EXCLUDED.fees,
			slippage = EXCLUDED.slippage,
			parameters_json = EXCLUDED.parameters_json,
			summary_json = EXCLUDED.summary_json,
			updated_at = EXCLUDED.updated_at
	`, run.RunId, run.StrategyId, run.InstrumentId, run.Timeframe, tsOrZero(run.StartTime), tsOrZero(run.EndTime), run.InitialCapital, run.Fees, run.Slippage, parameters, summary, tsOrNow(run.CreatedAt), tsOrNow(run.UpdatedAt))
	return run, err
}

func (r *Repository) AppendBacktestFills(ctx context.Context, runID string, fills []*databasev1.Fill) ([]*databasev1.Fill, error) {
	tx, err := r.db.BeginTx(ctx, nil)
	if err != nil {
		return nil, err
	}
	defer txRollback(tx)

	for _, fill := range fills {
		payload, marshalErr := marshalProto(fill)
		if marshalErr != nil {
			return nil, marshalErr
		}
		if _, execErr := tx.ExecContext(ctx, `
			INSERT INTO backtest_fills (run_id, fill_id, executed_at, fill_json)
			VALUES ($1, $2, $3, $4)
			ON CONFLICT (run_id, fill_id) DO UPDATE SET
				executed_at = EXCLUDED.executed_at,
				fill_json = EXCLUDED.fill_json
		`, runID, fill.Id, tsOrZero(fill.ExecutedAt), payload); execErr != nil {
			return nil, execErr
		}
	}

	if err = tx.Commit(); err != nil {
		return nil, err
	}
	return fills, nil
}

func (r *Repository) AppendBacktestEquityPoints(ctx context.Context, runID string, points []*databasev1.BacktestEquityPoint) ([]*databasev1.BacktestEquityPoint, error) {
	tx, err := r.db.BeginTx(ctx, nil)
	if err != nil {
		return nil, err
	}
	defer txRollback(tx)

	for _, point := range points {
		if _, execErr := tx.ExecContext(ctx, `
			INSERT INTO backtest_equity_points (run_id, timestamp, equity)
			VALUES ($1, $2, $3)
			ON CONFLICT (run_id, timestamp) DO UPDATE SET
				equity = EXCLUDED.equity
		`, runID, tsOrZero(point.Timestamp), point.Equity); execErr != nil {
			return nil, execErr
		}
	}

	if err = tx.Commit(); err != nil {
		return nil, err
	}
	return points, nil
}

func (r *Repository) GetBacktestRun(ctx context.Context, req *databasev1.GetBacktestRunRequest) (*databasev1.BacktestRunDetail, error) {
	row := r.db.QueryRowContext(ctx, `
		SELECT run_id, strategy_id, instrument_id, timeframe, start_time, end_time,
		       initial_capital, fees, slippage, parameters_json, summary_json, created_at, updated_at
		FROM backtest_runs
		WHERE run_id = $1
	`, req.RunId)
	run, err := scanBacktestRun(row)
	if err != nil {
		return nil, err
	}

	fillsRows, err := r.db.QueryContext(ctx, `
		SELECT fill_json
		FROM backtest_fills
		WHERE run_id = $1
		ORDER BY executed_at ASC
	`, req.RunId)
	if err != nil {
		return nil, err
	}
	defer fillsRows.Close()

	var fills []*databasev1.Fill
	for fillsRows.Next() {
		fill := &databasev1.Fill{}
		if err = scanPayload(fillsRows, fill); err != nil {
			return nil, err
		}
		fills = append(fills, fill)
	}
	if err = fillsRows.Err(); err != nil {
		return nil, err
	}

	pointRows, err := r.db.QueryContext(ctx, `
		SELECT timestamp, equity
		FROM backtest_equity_points
		WHERE run_id = $1
		ORDER BY timestamp ASC
	`, req.RunId)
	if err != nil {
		return nil, err
	}
	defer pointRows.Close()

	var points []*databasev1.BacktestEquityPoint
	for pointRows.Next() {
		var ts time.Time
		var equity string
		if err = pointRows.Scan(&ts, &equity); err != nil {
			return nil, err
		}
		points = append(points, &databasev1.BacktestEquityPoint{
			Timestamp: timestamppb.New(ts),
			Equity:    equity,
		})
	}
	return &databasev1.BacktestRunDetail{Run: run, Fills: fills, EquityCurve: points}, pointRows.Err()
}

func (r *Repository) ListBacktestRuns(ctx context.Context, req *databasev1.ListBacktestRunsRequest) ([]*databasev1.BacktestRun, error) {
	query := `
		SELECT run_id, strategy_id, instrument_id, timeframe, start_time, end_time,
		       initial_capital, fees, slippage, parameters_json, summary_json, created_at, updated_at
		FROM backtest_runs
	`
	clauses := []filterClause{
		{column: "strategy_id", value: req.StrategyId},
		{column: "instrument_id", value: req.InstrumentId},
	}
	query, args := buildWhere(query, clauses)
	query += fmt.Sprintf(" ORDER BY created_at DESC LIMIT $%d", len(args)+1)
	args = append(args, req.Limit)

	rows, err := r.db.QueryContext(ctx, query, args...)
	if err != nil {
		return nil, err
	}
	defer rows.Close()

	var runs []*databasev1.BacktestRun
	for rows.Next() {
		run, scanErr := scanBacktestRun(rows)
		if scanErr != nil {
			return nil, scanErr
		}
		runs = append(runs, run)
	}
	return runs, rows.Err()
}

func (r *Repository) UpsertLiveRun(ctx context.Context, run *databasev1.LiveRun) (*databasev1.LiveRun, error) {
	_, err := r.db.ExecContext(ctx, `
		INSERT INTO live_runs (id, strategy_id, instrument_id, status, started_at, updated_at)
		VALUES ($1, $2, $3, $4, $5, $6)
		ON CONFLICT (id) DO UPDATE SET
			strategy_id = EXCLUDED.strategy_id,
			instrument_id = EXCLUDED.instrument_id,
			status = EXCLUDED.status,
			started_at = EXCLUDED.started_at,
			updated_at = EXCLUDED.updated_at
	`, run.Id, run.StrategyId, run.InstrumentId, run.Status, tsOrZero(run.StartedAt), tsOrNow(run.UpdatedAt))
	return run, err
}

func (r *Repository) AppendLiveRunLogs(ctx context.Context, runID string, logs []*databasev1.LiveRunLog) ([]*databasev1.LiveRunLog, error) {
	tx, err := r.db.BeginTx(ctx, nil)
	if err != nil {
		return nil, err
	}
	defer txRollback(tx)

	for _, entry := range logs {
		fields, marshalErr := marshalStruct(entry.Fields)
		if marshalErr != nil {
			return nil, marshalErr
		}
		if _, execErr := tx.ExecContext(ctx, `
			INSERT INTO live_run_logs (run_id, log_id, level, message, fields_json, logged_at)
			VALUES ($1, $2, $3, $4, $5, $6)
			ON CONFLICT (run_id, log_id) DO UPDATE SET
				level = EXCLUDED.level,
				message = EXCLUDED.message,
				fields_json = EXCLUDED.fields_json,
				logged_at = EXCLUDED.logged_at
		`, runID, entry.LogId, entry.Level, entry.Message, fields, tsOrNow(entry.LoggedAt)); execErr != nil {
			return nil, execErr
		}
	}

	if err = tx.Commit(); err != nil {
		return nil, err
	}
	return logs, nil
}

func (r *Repository) GetLiveRun(ctx context.Context, req *databasev1.GetLiveRunRequest) (*databasev1.LiveRun, error) {
	row := r.db.QueryRowContext(ctx, `
		SELECT id, strategy_id, instrument_id, status, started_at, updated_at
		FROM live_runs
		WHERE id = $1
	`, req.RunId)

	var (
		id           string
		strategyID   string
		instrumentID string
		statusValue  string
		startedAt    time.Time
		updatedAt    time.Time
	)
	if err := row.Scan(&id, &strategyID, &instrumentID, &statusValue, &startedAt, &updatedAt); err != nil {
		return nil, err
	}
	return &databasev1.LiveRun{
		Id:           id,
		StrategyId:   strategyID,
		InstrumentId: instrumentID,
		Status:       statusValue,
		StartedAt:    timestamppb.New(startedAt),
		UpdatedAt:    timestamppb.New(updatedAt),
	}, nil
}

func (r *Repository) ListLiveRuns(ctx context.Context, req *databasev1.ListLiveRunsRequest) ([]*databasev1.LiveRun, error) {
	query := `
		SELECT id, strategy_id, instrument_id, status, started_at, updated_at
		FROM live_runs
	`
	query, args := buildWhere(query, []filterClause{
		{column: "strategy_id", value: req.StrategyId},
		{column: "instrument_id", value: req.InstrumentId},
		{column: "status", value: req.Status},
	})
	query += fmt.Sprintf(" ORDER BY updated_at DESC LIMIT $%d", len(args)+1)
	args = append(args, req.Limit)

	rows, err := r.db.QueryContext(ctx, query, args...)
	if err != nil {
		return nil, err
	}
	defer rows.Close()

	var runs []*databasev1.LiveRun
	for rows.Next() {
		run, scanErr := scanLiveRun(rows)
		if scanErr != nil {
			return nil, scanErr
		}
		runs = append(runs, run)
	}
	return runs, rows.Err()
}

func (r *Repository) UpsertAnalyticsSnapshot(ctx context.Context, snapshot *databasev1.AnalyticsSnapshot) (*databasev1.AnalyticsSnapshot, error) {
	payload, err := marshalStruct(snapshot.Payload)
	if err != nil {
		return nil, err
	}
	_, err = r.db.ExecContext(ctx, `
		INSERT INTO analytics_snapshots (snapshot_id, account_id, strategy_id, snapshot_type, payload_json, captured_at)
		VALUES ($1, $2, $3, $4, $5, $6)
		ON CONFLICT (snapshot_id) DO UPDATE SET
			account_id = EXCLUDED.account_id,
			strategy_id = EXCLUDED.strategy_id,
			snapshot_type = EXCLUDED.snapshot_type,
			payload_json = EXCLUDED.payload_json,
			captured_at = EXCLUDED.captured_at
	`, snapshot.SnapshotId, snapshot.AccountId, snapshot.StrategyId, snapshot.SnapshotType, payload, tsOrNow(snapshot.CapturedAt))
	return snapshot, err
}

func (r *Repository) ListAnalyticsSnapshots(ctx context.Context, req *databasev1.ListAnalyticsSnapshotsRequest) ([]*databasev1.AnalyticsSnapshot, error) {
	query := `
		SELECT snapshot_id, account_id, strategy_id, snapshot_type, payload_json, captured_at
		FROM analytics_snapshots
	`
	clauses := []filterClause{
		{column: "account_id", value: req.AccountId},
		{column: "strategy_id", value: req.StrategyId},
		{column: "snapshot_type", value: req.SnapshotType},
	}
	query, args := buildWhere(query, clauses)
	index := len(args) + 1
	if req.StartTime != nil {
		query += prefixWhere(len(args) == 0)
		query += fmt.Sprintf("captured_at >= $%d", index)
		args = append(args, req.StartTime.AsTime())
		index++
	}
	if req.EndTime != nil {
		query += prefixWhere(len(args) == 0 && req.StartTime == nil)
		query += fmt.Sprintf("captured_at <= $%d", index)
		args = append(args, req.EndTime.AsTime())
		index++
	}
	query += fmt.Sprintf(" ORDER BY captured_at DESC LIMIT $%d", index)
	args = append(args, req.Limit)

	rows, err := r.db.QueryContext(ctx, query, args...)
	if err != nil {
		return nil, err
	}
	defer rows.Close()

	var snapshots []*databasev1.AnalyticsSnapshot
	for rows.Next() {
		snapshot, scanErr := scanAnalyticsSnapshot(rows)
		if scanErr != nil {
			return nil, scanErr
		}
		snapshots = append(snapshots, snapshot)
	}
	return snapshots, rows.Err()
}

type filterClause struct {
	column string
	value  string
}

func buildWhere(base string, clauses []filterClause) (string, []any) {
	query := base
	args := make([]any, 0, len(clauses))
	index := 1
	for _, clause := range clauses {
		if strings.TrimSpace(clause.value) == "" {
			continue
		}
		query += prefixWhere(len(args) == 0)
		query += fmt.Sprintf("%s = $%d", clause.column, index)
		args = append(args, clause.value)
		index++
	}
	return query, args
}

func prefixWhere(first bool) string {
	if first {
		return " WHERE "
	}
	return " AND "
}

func (r *Repository) queryPayloadRows(ctx context.Context, baseQuery string, clauses []filterClause, orderBy string, limit int32) (*sql.Rows, error) {
	query, args := buildWhere(baseQuery, clauses)
	query += fmt.Sprintf(" ORDER BY %s LIMIT $%d", orderBy, len(args)+1)
	args = append(args, limit)
	return r.db.QueryContext(ctx, query, args...)
}

func scanPayload(scanner interface{ Scan(dest ...any) error }, msg proto.Message) error {
	var payload []byte
	if err := scanner.Scan(&payload); err != nil {
		return err
	}
	return unmarshalProto(payload, msg)
}

func scanStrategyVersion(scanner interface{ Scan(dest ...any) error }) (*databasev1.StrategyVersion, error) {
	var (
		strategyID    string
		version       string
		state         string
		instrumentIDs []byte
		indicatorRefs []byte
		parameters    []byte
		createdAt     time.Time
	)
	if err := scanner.Scan(&strategyID, &version, &state, &instrumentIDs, &indicatorRefs, &parameters, &createdAt); err != nil {
		return nil, err
	}
	var instrumentList []string
	if err := json.Unmarshal(instrumentIDs, &instrumentList); err != nil {
		return nil, err
	}
	var indicatorList []string
	if err := json.Unmarshal(indicatorRefs, &indicatorList); err != nil {
		return nil, err
	}
	parametersStruct, err := unmarshalStruct(parameters)
	if err != nil {
		return nil, err
	}
	return &databasev1.StrategyVersion{
		StrategyId:    strategyID,
		Version:       version,
		State:         state,
		InstrumentIds: instrumentList,
		IndicatorRefs: indicatorList,
		Parameters:    parametersStruct,
		CreatedAt:     timestamppb.New(createdAt),
	}, nil
}

func scanBacktestRun(scanner interface{ Scan(dest ...any) error }) (*databasev1.BacktestRun, error) {
	var (
		runID          string
		strategyID     string
		instrumentID   string
		timeframe      string
		startTime      time.Time
		endTime        time.Time
		initialCapital string
		fees           string
		slippage       string
		parameters     []byte
		summary        []byte
		createdAt      time.Time
		updatedAt      time.Time
	)
	if err := scanner.Scan(&runID, &strategyID, &instrumentID, &timeframe, &startTime, &endTime, &initialCapital, &fees, &slippage, &parameters, &summary, &createdAt, &updatedAt); err != nil {
		return nil, err
	}
	parametersStruct, err := unmarshalStruct(parameters)
	if err != nil {
		return nil, err
	}
	summaryMsg := &databasev1.PerformanceSummary{}
	if err = unmarshalProto(summary, summaryMsg); err != nil {
		return nil, err
	}
	return &databasev1.BacktestRun{
		RunId:          runID,
		StrategyId:     strategyID,
		InstrumentId:   instrumentID,
		Timeframe:      timeframe,
		StartTime:      timestamppb.New(startTime),
		EndTime:        timestamppb.New(endTime),
		InitialCapital: initialCapital,
		Fees:           fees,
		Slippage:       slippage,
		Parameters:     parametersStruct,
		Summary:        summaryMsg,
		CreatedAt:      timestamppb.New(createdAt),
		UpdatedAt:      timestamppb.New(updatedAt),
	}, nil
}

func scanLiveRun(scanner interface{ Scan(dest ...any) error }) (*databasev1.LiveRun, error) {
	var (
		id           string
		strategyID   string
		instrumentID string
		statusValue  string
		startedAt    time.Time
		updatedAt    time.Time
	)
	if err := scanner.Scan(&id, &strategyID, &instrumentID, &statusValue, &startedAt, &updatedAt); err != nil {
		return nil, err
	}
	return &databasev1.LiveRun{
		Id:           id,
		StrategyId:   strategyID,
		InstrumentId: instrumentID,
		Status:       statusValue,
		StartedAt:    timestamppb.New(startedAt),
		UpdatedAt:    timestamppb.New(updatedAt),
	}, nil
}

func scanAnalyticsSnapshot(scanner interface{ Scan(dest ...any) error }) (*databasev1.AnalyticsSnapshot, error) {
	var (
		snapshotID   string
		accountID    string
		strategyID   string
		snapshotType string
		payload      []byte
		capturedAt   time.Time
	)
	if err := scanner.Scan(&snapshotID, &accountID, &strategyID, &snapshotType, &payload, &capturedAt); err != nil {
		return nil, err
	}
	payloadStruct, err := unmarshalStruct(payload)
	if err != nil {
		return nil, err
	}
	return &databasev1.AnalyticsSnapshot{
		SnapshotId:   snapshotID,
		AccountId:    accountID,
		StrategyId:   strategyID,
		SnapshotType: snapshotType,
		Payload:      payloadStruct,
		CapturedAt:   timestamppb.New(capturedAt),
	}, nil
}

func marshalProto(msg proto.Message) ([]byte, error) {
	if msg == nil {
		return []byte("{}"), nil
	}
	return (protojson.MarshalOptions{UseProtoNames: true}).Marshal(msg)
}

func unmarshalProto(data []byte, msg proto.Message) error {
	if len(data) == 0 {
		return nil
	}
	return (protojson.UnmarshalOptions{DiscardUnknown: true}).Unmarshal(data, msg)
}

func marshalStruct(value *structpb.Struct) ([]byte, error) {
	if value == nil {
		return []byte("{}"), nil
	}
	return (protojson.MarshalOptions{UseProtoNames: true}).Marshal(value)
}

func unmarshalStruct(data []byte) (*structpb.Struct, error) {
	if len(data) == 0 {
		return &structpb.Struct{Fields: map[string]*structpb.Value{}}, nil
	}
	value := &structpb.Struct{}
	if err := (protojson.UnmarshalOptions{DiscardUnknown: true}).Unmarshal(data, value); err != nil {
		return nil, err
	}
	return value, nil
}

func tsOrZero(ts *timestamppb.Timestamp) time.Time {
	if ts == nil {
		return time.Time{}
	}
	return ts.AsTime()
}

func tsOrNow(ts *timestamppb.Timestamp) time.Time {
	if ts == nil {
		return time.Now().UTC()
	}
	return ts.AsTime()
}

func nullableTimestamp(ts *timestamppb.Timestamp) any {
	if ts == nil {
		return nil
	}
	return ts.AsTime()
}

func txRollback(tx *sql.Tx) {
	if tx == nil {
		return
	}
	_ = tx.Rollback()
}

var _ ports.Repository = (*Repository)(nil)
