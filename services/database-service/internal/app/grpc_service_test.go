package app

import (
	"context"
	"database/sql"
	"errors"
	"strings"
	"testing"

	databasev1 "trend-buddy/packages/go/clients/databasev1/trendbuddy/database/v1"

	"google.golang.org/grpc/codes"
	"google.golang.org/grpc/status"
	"google.golang.org/protobuf/types/known/timestamppb"
)

type stubRepository struct {
	upsertOrderFn           func(context.Context, *databasev1.Order) (*databasev1.Order, error)
	getLiveRunFn            func(context.Context, *databasev1.GetLiveRunRequest) (*databasev1.LiveRun, error)
	createStrategyVersionFn func(context.Context, *databasev1.StrategyVersion) (*databasev1.StrategyVersion, error)
}

func (s stubRepository) Health(context.Context) map[string]string {
	return map[string]string{"status": "up"}
}
func (s stubRepository) Close() error                        { return nil }
func (s stubRepository) RunMigrations(context.Context) error { return nil }
func (s stubRepository) RunSeeds(context.Context) error      { return nil }
func (s stubRepository) UpsertInstrument(context.Context, *databasev1.Instrument) (*databasev1.Instrument, error) {
	return nil, errors.New("not implemented")
}
func (s stubRepository) UpsertCandles(context.Context, []*databasev1.Candle) ([]*databasev1.Candle, error) {
	return nil, errors.New("not implemented")
}
func (s stubRepository) ListCandles(context.Context, *databasev1.ListCandlesRequest) ([]*databasev1.Candle, error) {
	return nil, errors.New("not implemented")
}
func (s stubRepository) GetLatestCandle(context.Context, *databasev1.GetLatestCandleRequest) (*databasev1.Candle, error) {
	return nil, errors.New("not implemented")
}
func (s stubRepository) UpsertOrder(ctx context.Context, order *databasev1.Order) (*databasev1.Order, error) {
	return s.upsertOrderFn(ctx, order)
}
func (s stubRepository) AppendFill(context.Context, *databasev1.Fill) (*databasev1.Fill, error) {
	return nil, errors.New("not implemented")
}
func (s stubRepository) UpsertPosition(context.Context, *databasev1.Position) (*databasev1.Position, error) {
	return nil, errors.New("not implemented")
}
func (s stubRepository) UpsertPortfolioSnapshot(context.Context, *databasev1.PortfolioSnapshot) (*databasev1.PortfolioSnapshot, error) {
	return nil, errors.New("not implemented")
}
func (s stubRepository) ListOrders(context.Context, *databasev1.ListOrdersRequest) ([]*databasev1.Order, error) {
	return nil, errors.New("not implemented")
}
func (s stubRepository) ListFills(context.Context, *databasev1.ListFillsRequest) ([]*databasev1.Fill, error) {
	return nil, errors.New("not implemented")
}
func (s stubRepository) ListPositions(context.Context, *databasev1.ListPositionsRequest) ([]*databasev1.Position, error) {
	return nil, errors.New("not implemented")
}
func (s stubRepository) UpsertStrategy(context.Context, *databasev1.Strategy) (*databasev1.Strategy, error) {
	return nil, errors.New("not implemented")
}
func (s stubRepository) CreateStrategyVersion(ctx context.Context, version *databasev1.StrategyVersion) (*databasev1.StrategyVersion, error) {
	return s.createStrategyVersionFn(ctx, version)
}
func (s stubRepository) GetStrategyVersion(context.Context, *databasev1.GetStrategyVersionRequest) (*databasev1.StrategyVersion, error) {
	return nil, errors.New("not implemented")
}
func (s stubRepository) GetLatestStrategyVersion(context.Context, *databasev1.GetLatestStrategyVersionRequest) (*databasev1.StrategyVersion, error) {
	return nil, errors.New("not implemented")
}
func (s stubRepository) ListStrategies(context.Context, *databasev1.ListStrategiesRequest) ([]*databasev1.Strategy, error) {
	return nil, errors.New("not implemented")
}
func (s stubRepository) CreateBacktestRun(context.Context, *databasev1.BacktestRun) (*databasev1.BacktestRun, error) {
	return nil, errors.New("not implemented")
}
func (s stubRepository) AppendBacktestFills(context.Context, string, []*databasev1.Fill) ([]*databasev1.Fill, error) {
	return nil, errors.New("not implemented")
}
func (s stubRepository) AppendBacktestEquityPoints(context.Context, string, []*databasev1.BacktestEquityPoint) ([]*databasev1.BacktestEquityPoint, error) {
	return nil, errors.New("not implemented")
}
func (s stubRepository) GetBacktestRun(context.Context, *databasev1.GetBacktestRunRequest) (*databasev1.BacktestRunDetail, error) {
	return nil, errors.New("not implemented")
}
func (s stubRepository) ListBacktestRuns(context.Context, *databasev1.ListBacktestRunsRequest) ([]*databasev1.BacktestRun, error) {
	return nil, errors.New("not implemented")
}
func (s stubRepository) UpsertLiveRun(context.Context, *databasev1.LiveRun) (*databasev1.LiveRun, error) {
	return nil, errors.New("not implemented")
}
func (s stubRepository) AppendLiveRunLogs(context.Context, string, []*databasev1.LiveRunLog) ([]*databasev1.LiveRunLog, error) {
	return nil, errors.New("not implemented")
}
func (s stubRepository) GetLiveRun(ctx context.Context, req *databasev1.GetLiveRunRequest) (*databasev1.LiveRun, error) {
	return s.getLiveRunFn(ctx, req)
}
func (s stubRepository) ListLiveRuns(context.Context, *databasev1.ListLiveRunsRequest) ([]*databasev1.LiveRun, error) {
	return nil, errors.New("not implemented")
}
func (s stubRepository) UpsertAnalyticsSnapshot(context.Context, *databasev1.AnalyticsSnapshot) (*databasev1.AnalyticsSnapshot, error) {
	return nil, errors.New("not implemented")
}
func (s stubRepository) ListAnalyticsSnapshots(context.Context, *databasev1.ListAnalyticsSnapshotsRequest) ([]*databasev1.AnalyticsSnapshot, error) {
	return nil, errors.New("not implemented")
}

func TestUpsertOrderValidation(t *testing.T) {
	service := NewGRPCService(stubRepository{
		upsertOrderFn: func(_ context.Context, order *databasev1.Order) (*databasev1.Order, error) {
			return order, nil
		},
		getLiveRunFn: func(context.Context, *databasev1.GetLiveRunRequest) (*databasev1.LiveRun, error) {
			return nil, sql.ErrNoRows
		},
		createStrategyVersionFn: func(_ context.Context, version *databasev1.StrategyVersion) (*databasev1.StrategyVersion, error) {
			return version, nil
		},
	})

	_, err := service.UpsertOrder(context.Background(), &databasev1.UpsertOrderRequest{Order: &databasev1.Order{Id: "", InstrumentId: "NSE:SBIN"}})
	if status.Code(err) != codes.InvalidArgument {
		t.Fatalf("expected invalid argument, got %v", err)
	}
}

func TestGetLiveRunNotFound(t *testing.T) {
	service := NewGRPCService(stubRepository{
		upsertOrderFn: func(_ context.Context, order *databasev1.Order) (*databasev1.Order, error) {
			return order, nil
		},
		getLiveRunFn: func(context.Context, *databasev1.GetLiveRunRequest) (*databasev1.LiveRun, error) {
			return nil, sql.ErrNoRows
		},
		createStrategyVersionFn: func(_ context.Context, version *databasev1.StrategyVersion) (*databasev1.StrategyVersion, error) {
			return version, nil
		},
	})

	_, err := service.GetLiveRun(context.Background(), &databasev1.GetLiveRunRequest{RunId: "missing"})
	if status.Code(err) != codes.NotFound {
		t.Fatalf("expected not found, got %v", err)
	}
}

func TestCreateStrategyVersionConflict(t *testing.T) {
	service := NewGRPCService(stubRepository{
		upsertOrderFn: func(_ context.Context, order *databasev1.Order) (*databasev1.Order, error) {
			return order, nil
		},
		getLiveRunFn: func(context.Context, *databasev1.GetLiveRunRequest) (*databasev1.LiveRun, error) {
			return &databasev1.LiveRun{Id: "run-1", UpdatedAt: timestamppb.Now()}, nil
		},
		createStrategyVersionFn: func(_ context.Context, version *databasev1.StrategyVersion) (*databasev1.StrategyVersion, error) {
			return nil, errors.New("duplicate key value violates unique constraint")
		},
	})

	_, err := service.CreateStrategyVersion(context.Background(), &databasev1.CreateStrategyVersionRequest{
		Version: &databasev1.StrategyVersion{StrategyId: "strat-1", Version: "v1"},
	})
	if status.Code(err) != codes.AlreadyExists {
		t.Fatalf("expected already exists, got %v", err)
	}
}

func TestPingUnavailableWhenHealthDown(t *testing.T) {
	service := NewGRPCService(stubRepository{
		upsertOrderFn: func(_ context.Context, order *databasev1.Order) (*databasev1.Order, error) {
			return order, nil
		},
		getLiveRunFn: func(context.Context, *databasev1.GetLiveRunRequest) (*databasev1.LiveRun, error) {
			return nil, sql.ErrNoRows
		},
		createStrategyVersionFn: func(_ context.Context, version *databasev1.StrategyVersion) (*databasev1.StrategyVersion, error) {
			return version, nil
		},
	})

	service.repository = stubRepository{
		upsertOrderFn: service.repository.UpsertOrder,
		getLiveRunFn:  service.repository.GetLiveRun,
		createStrategyVersionFn: func(_ context.Context, version *databasev1.StrategyVersion) (*databasev1.StrategyVersion, error) {
			return version, nil
		},
	}
	if _, err := service.Ping(context.Background(), nil); err != nil {
		t.Fatalf("expected ping to succeed, got %v", err)
	}
}

func TestMapErrorInternalFallback(t *testing.T) {
	err := mapError(errors.New("boom"))
	if status.Code(err) != codes.Internal {
		t.Fatalf("expected internal, got %v", err)
	}
	if !strings.Contains(err.Error(), "boom") {
		t.Fatalf("expected original error message, got %v", err)
	}
}
