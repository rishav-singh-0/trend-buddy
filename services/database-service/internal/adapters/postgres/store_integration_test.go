package postgres

import (
	"context"
	"os"
	"testing"
	"time"

	databasev1 "trend-buddy/packages/go/clients/databasev1/trendbuddy/database/v1"

	"google.golang.org/protobuf/types/known/structpb"
	"google.golang.org/protobuf/types/known/timestamppb"
)

func TestRepositoryPostgresIntegration(t *testing.T) {
	dsn := os.Getenv("DATABASE_SERVICE_TEST_DSN")
	if dsn == "" {
		t.Skip("DATABASE_SERVICE_TEST_DSN is not set")
	}

	repository, err := New(dsn)
	if err != nil {
		t.Fatalf("new repository: %v", err)
	}
	defer repository.Close()

	ctx := context.Background()
	if err = repository.RunMigrations(ctx); err != nil {
		t.Fatalf("run migrations: %v", err)
	}

	instrument := &databasev1.Instrument{
		Id:         "NSE:SBIN",
		Symbol:     "SBIN",
		Venue:      "NSE",
		AssetClass: "equity",
	}
	if _, err = repository.UpsertInstrument(ctx, instrument); err != nil {
		t.Fatalf("upsert instrument: %v", err)
	}

	ts := timestamppb.New(time.Date(2024, 1, 1, 9, 15, 0, 0, time.UTC))
	candle := &databasev1.Candle{
		InstrumentId: instrument.Id,
		Timeframe:    "1m",
		Timestamp:    ts,
		Open:         "100.0",
		High:         "101.0",
		Low:          "99.5",
		Close:        "100.5",
		Volume:       "1000",
		DataClass:    "historical",
	}
	if _, err = repository.UpsertCandles(ctx, []*databasev1.Candle{candle, candle}); err != nil {
		t.Fatalf("upsert candles: %v", err)
	}
	candles, err := repository.ListCandles(ctx, &databasev1.ListCandlesRequest{
		InstrumentId: instrument.Id,
		Timeframe:    "1m",
		Limit:        10,
	})
	if err != nil {
		t.Fatalf("list candles: %v", err)
	}
	if len(candles) != 1 {
		t.Fatalf("expected one candle after idempotent upsert, got %d", len(candles))
	}

	strategy := &databasev1.Strategy{
		Id:        "strat-1",
		Name:      "Mean Reversion",
		State:     "draft",
		CreatedAt: timestamppb.Now(),
		UpdatedAt: timestamppb.Now(),
	}
	if _, err = repository.UpsertStrategy(ctx, strategy); err != nil {
		t.Fatalf("upsert strategy: %v", err)
	}
	if _, err = repository.CreateStrategyVersion(ctx, &databasev1.StrategyVersion{
		StrategyId:    strategy.Id,
		Version:       "v1",
		State:         "draft",
		InstrumentIds: []string{instrument.Id},
		IndicatorRefs: []string{"ema"},
		Parameters:    &structpb.Struct{Fields: map[string]*structpb.Value{}},
		CreatedAt:     timestamppb.Now(),
	}); err != nil {
		t.Fatalf("create strategy version: %v", err)
	}

	run := &databasev1.BacktestRun{
		RunId:          "backtest-1",
		StrategyId:     strategy.Id,
		InstrumentId:   instrument.Id,
		Timeframe:      "1m",
		StartTime:      ts,
		EndTime:        timestamppb.New(ts.AsTime().Add(5 * time.Minute)),
		InitialCapital: "100000",
		Fees:           "10",
		Slippage:       "2",
		Parameters:     &structpb.Struct{Fields: map[string]*structpb.Value{}},
		Summary:        &databasev1.PerformanceSummary{Period: "session", TradeCount: 1},
		CreatedAt:      timestamppb.Now(),
		UpdatedAt:      timestamppb.Now(),
	}
	if _, err = repository.CreateBacktestRun(ctx, run); err != nil {
		t.Fatalf("create backtest run: %v", err)
	}
	if _, err = repository.AppendBacktestEquityPoints(ctx, run.RunId, []*databasev1.BacktestEquityPoint{{Timestamp: ts, Equity: "100100"}}); err != nil {
		t.Fatalf("append equity points: %v", err)
	}
	detail, err := repository.GetBacktestRun(ctx, &databasev1.GetBacktestRunRequest{RunId: run.RunId})
	if err != nil {
		t.Fatalf("get backtest run: %v", err)
	}
	if detail.Run.RunId != run.RunId {
		t.Fatalf("expected run %s, got %s", run.RunId, detail.Run.RunId)
	}

	liveRun := &databasev1.LiveRun{
		Id:           "live-1",
		StrategyId:   strategy.Id,
		InstrumentId: instrument.Id,
		Status:       "running",
		StartedAt:    timestamppb.Now(),
		UpdatedAt:    timestamppb.Now(),
	}
	if _, err = repository.UpsertLiveRun(ctx, liveRun); err != nil {
		t.Fatalf("upsert live run: %v", err)
	}
	if _, err = repository.AppendLiveRunLogs(ctx, liveRun.Id, []*databasev1.LiveRunLog{{
		LogId:    "log-1",
		RunId:    liveRun.Id,
		Level:    "info",
		Message:  "started",
		Fields:   &structpb.Struct{Fields: map[string]*structpb.Value{}},
		LoggedAt: timestamppb.Now(),
	}}); err != nil {
		t.Fatalf("append live run logs: %v", err)
	}

	if _, err = repository.UpsertAnalyticsSnapshot(ctx, &databasev1.AnalyticsSnapshot{
		SnapshotId:   "snap-1",
		AccountId:    "acct-1",
		StrategyId:   strategy.Id,
		SnapshotType: "portfolio",
		Payload:      &structpb.Struct{Fields: map[string]*structpb.Value{}},
		CapturedAt:   timestamppb.Now(),
	}); err != nil {
		t.Fatalf("upsert analytics snapshot: %v", err)
	}
	snapshots, err := repository.ListAnalyticsSnapshots(ctx, &databasev1.ListAnalyticsSnapshotsRequest{
		AccountId: "acct-1",
		Limit:     10,
	})
	if err != nil {
		t.Fatalf("list analytics snapshots: %v", err)
	}
	if len(snapshots) != 1 {
		t.Fatalf("expected one analytics snapshot, got %d", len(snapshots))
	}
}
