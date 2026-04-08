package ports

import (
	"context"

	databasev1 "trend-buddy/packages/go/clients/databasev1/trendbuddy/database/v1"
)

type Repository interface {
	Health(context.Context) map[string]string
	Close() error
	RunMigrations(context.Context) error
	RunSeeds(context.Context) error

	UpsertInstrument(context.Context, *databasev1.Instrument) (*databasev1.Instrument, error)
	UpsertCandles(context.Context, []*databasev1.Candle) ([]*databasev1.Candle, error)
	ListCandles(context.Context, *databasev1.ListCandlesRequest) ([]*databasev1.Candle, error)
	GetLatestCandle(context.Context, *databasev1.GetLatestCandleRequest) (*databasev1.Candle, error)

	UpsertOrder(context.Context, *databasev1.Order) (*databasev1.Order, error)
	AppendFill(context.Context, *databasev1.Fill) (*databasev1.Fill, error)
	UpsertPosition(context.Context, *databasev1.Position) (*databasev1.Position, error)
	UpsertPortfolioSnapshot(context.Context, *databasev1.PortfolioSnapshot) (*databasev1.PortfolioSnapshot, error)
	ListOrders(context.Context, *databasev1.ListOrdersRequest) ([]*databasev1.Order, error)
	ListFills(context.Context, *databasev1.ListFillsRequest) ([]*databasev1.Fill, error)
	ListPositions(context.Context, *databasev1.ListPositionsRequest) ([]*databasev1.Position, error)

	UpsertStrategy(context.Context, *databasev1.Strategy) (*databasev1.Strategy, error)
	CreateStrategyVersion(context.Context, *databasev1.StrategyVersion) (*databasev1.StrategyVersion, error)
	GetStrategyVersion(context.Context, *databasev1.GetStrategyVersionRequest) (*databasev1.StrategyVersion, error)
	GetLatestStrategyVersion(context.Context, *databasev1.GetLatestStrategyVersionRequest) (*databasev1.StrategyVersion, error)
	ListStrategies(context.Context, *databasev1.ListStrategiesRequest) ([]*databasev1.Strategy, error)

	CreateBacktestRun(context.Context, *databasev1.BacktestRun) (*databasev1.BacktestRun, error)
	AppendBacktestFills(context.Context, string, []*databasev1.Fill) ([]*databasev1.Fill, error)
	AppendBacktestEquityPoints(context.Context, string, []*databasev1.BacktestEquityPoint) ([]*databasev1.BacktestEquityPoint, error)
	GetBacktestRun(context.Context, *databasev1.GetBacktestRunRequest) (*databasev1.BacktestRunDetail, error)
	ListBacktestRuns(context.Context, *databasev1.ListBacktestRunsRequest) ([]*databasev1.BacktestRun, error)

	UpsertLiveRun(context.Context, *databasev1.LiveRun) (*databasev1.LiveRun, error)
	AppendLiveRunLogs(context.Context, string, []*databasev1.LiveRunLog) ([]*databasev1.LiveRunLog, error)
	GetLiveRun(context.Context, *databasev1.GetLiveRunRequest) (*databasev1.LiveRun, error)
	ListLiveRuns(context.Context, *databasev1.ListLiveRunsRequest) ([]*databasev1.LiveRun, error)

	UpsertAnalyticsSnapshot(context.Context, *databasev1.AnalyticsSnapshot) (*databasev1.AnalyticsSnapshot, error)
	ListAnalyticsSnapshots(context.Context, *databasev1.ListAnalyticsSnapshotsRequest) ([]*databasev1.AnalyticsSnapshot, error)
}
