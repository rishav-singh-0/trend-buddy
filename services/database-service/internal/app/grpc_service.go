package app

import (
	"context"
	"database/sql"
	"errors"
	"strings"

	databasev1 "trend-buddy/packages/go/clients/databasev1/trendbuddy/database/v1"
	"trend-buddy/services/database-service/internal/ports"

	"google.golang.org/grpc/codes"
	"google.golang.org/grpc/status"
	"google.golang.org/protobuf/types/known/emptypb"
)

type GRPCService struct {
	databasev1.UnimplementedMarketDataStoreServer
	databasev1.UnimplementedExecutionStoreServer
	databasev1.UnimplementedStrategyStoreServer
	databasev1.UnimplementedBacktestStoreServer
	databasev1.UnimplementedLiveRunStoreServer
	databasev1.UnimplementedAnalyticsStoreServer

	repository ports.Repository
}

func NewGRPCService(repository ports.Repository) *GRPCService {
	return &GRPCService{repository: repository}
}

func (s *GRPCService) UpsertInstrument(ctx context.Context, req *databasev1.UpsertInstrumentRequest) (*databasev1.UpsertInstrumentResponse, error) {
	if req == nil || req.Instrument == nil {
		return nil, status.Error(codes.InvalidArgument, "instrument is required")
	}
	if strings.TrimSpace(req.Instrument.Id) == "" || strings.TrimSpace(req.Instrument.Symbol) == "" {
		return nil, status.Error(codes.InvalidArgument, "instrument id and symbol are required")
	}

	instrument, err := s.repository.UpsertInstrument(ctx, req.Instrument)
	if err != nil {
		return nil, mapError(err)
	}
	return &databasev1.UpsertInstrumentResponse{Instrument: instrument}, nil
}

func (s *GRPCService) UpsertCandles(ctx context.Context, req *databasev1.UpsertCandlesRequest) (*databasev1.UpsertCandlesResponse, error) {
	if req == nil || len(req.Candles) == 0 {
		return nil, status.Error(codes.InvalidArgument, "at least one candle is required")
	}
	for _, candle := range req.Candles {
		if candle == nil || strings.TrimSpace(candle.InstrumentId) == "" || strings.TrimSpace(candle.Timeframe) == "" || candle.Timestamp == nil {
			return nil, status.Error(codes.InvalidArgument, "each candle requires instrument_id, timeframe, and timestamp")
		}
	}

	candles, err := s.repository.UpsertCandles(ctx, req.Candles)
	if err != nil {
		return nil, mapError(err)
	}
	return &databasev1.UpsertCandlesResponse{Candles: candles}, nil
}

func (s *GRPCService) ListCandles(ctx context.Context, req *databasev1.ListCandlesRequest) (*databasev1.ListCandlesResponse, error) {
	if req == nil || strings.TrimSpace(req.InstrumentId) == "" || strings.TrimSpace(req.Timeframe) == "" {
		return nil, status.Error(codes.InvalidArgument, "instrument_id and timeframe are required")
	}

	candles, err := s.repository.ListCandles(ctx, normalizeListCandlesRequest(req))
	if err != nil {
		return nil, mapError(err)
	}
	return &databasev1.ListCandlesResponse{Candles: candles}, nil
}

func (s *GRPCService) GetLatestCandle(ctx context.Context, req *databasev1.GetLatestCandleRequest) (*databasev1.GetLatestCandleResponse, error) {
	if req == nil || strings.TrimSpace(req.InstrumentId) == "" || strings.TrimSpace(req.Timeframe) == "" {
		return nil, status.Error(codes.InvalidArgument, "instrument_id and timeframe are required")
	}

	candle, err := s.repository.GetLatestCandle(ctx, req)
	if err != nil {
		return nil, mapError(err)
	}
	return &databasev1.GetLatestCandleResponse{Candle: candle}, nil
}

func (s *GRPCService) UpsertOrder(ctx context.Context, req *databasev1.UpsertOrderRequest) (*databasev1.UpsertOrderResponse, error) {
	if req == nil || req.Order == nil {
		return nil, status.Error(codes.InvalidArgument, "order is required")
	}
	if strings.TrimSpace(req.Order.Id) == "" || strings.TrimSpace(req.Order.InstrumentId) == "" {
		return nil, status.Error(codes.InvalidArgument, "order id and instrument_id are required")
	}

	order, err := s.repository.UpsertOrder(ctx, req.Order)
	if err != nil {
		return nil, mapError(err)
	}
	return &databasev1.UpsertOrderResponse{Order: order}, nil
}

func (s *GRPCService) AppendFill(ctx context.Context, req *databasev1.AppendFillRequest) (*databasev1.AppendFillResponse, error) {
	if req == nil || req.Fill == nil {
		return nil, status.Error(codes.InvalidArgument, "fill is required")
	}
	if strings.TrimSpace(req.Fill.Id) == "" || strings.TrimSpace(req.Fill.OrderId) == "" {
		return nil, status.Error(codes.InvalidArgument, "fill id and order_id are required")
	}

	fill, err := s.repository.AppendFill(ctx, req.Fill)
	if err != nil {
		return nil, mapError(err)
	}
	return &databasev1.AppendFillResponse{Fill: fill}, nil
}

func (s *GRPCService) UpsertPosition(ctx context.Context, req *databasev1.UpsertPositionRequest) (*databasev1.UpsertPositionResponse, error) {
	if req == nil || req.Position == nil {
		return nil, status.Error(codes.InvalidArgument, "position is required")
	}
	if strings.TrimSpace(req.Position.Id) == "" || strings.TrimSpace(req.Position.InstrumentId) == "" {
		return nil, status.Error(codes.InvalidArgument, "position id and instrument_id are required")
	}

	position, err := s.repository.UpsertPosition(ctx, req.Position)
	if err != nil {
		return nil, mapError(err)
	}
	return &databasev1.UpsertPositionResponse{Position: position}, nil
}

func (s *GRPCService) UpsertPortfolioSnapshot(ctx context.Context, req *databasev1.UpsertPortfolioSnapshotRequest) (*databasev1.UpsertPortfolioSnapshotResponse, error) {
	if req == nil || req.Snapshot == nil {
		return nil, status.Error(codes.InvalidArgument, "snapshot is required")
	}
	if strings.TrimSpace(req.Snapshot.SnapshotId) == "" || strings.TrimSpace(req.Snapshot.AccountId) == "" {
		return nil, status.Error(codes.InvalidArgument, "snapshot_id and account_id are required")
	}

	snapshot, err := s.repository.UpsertPortfolioSnapshot(ctx, req.Snapshot)
	if err != nil {
		return nil, mapError(err)
	}
	return &databasev1.UpsertPortfolioSnapshotResponse{Snapshot: snapshot}, nil
}

func (s *GRPCService) ListOrders(ctx context.Context, req *databasev1.ListOrdersRequest) (*databasev1.ListOrdersResponse, error) {
	orders, err := s.repository.ListOrders(ctx, normalizeListOrdersRequest(req))
	if err != nil {
		return nil, mapError(err)
	}
	return &databasev1.ListOrdersResponse{Orders: orders}, nil
}

func (s *GRPCService) ListFills(ctx context.Context, req *databasev1.ListFillsRequest) (*databasev1.ListFillsResponse, error) {
	fills, err := s.repository.ListFills(ctx, normalizeListFillsRequest(req))
	if err != nil {
		return nil, mapError(err)
	}
	return &databasev1.ListFillsResponse{Fills: fills}, nil
}

func (s *GRPCService) ListPositions(ctx context.Context, req *databasev1.ListPositionsRequest) (*databasev1.ListPositionsResponse, error) {
	positions, err := s.repository.ListPositions(ctx, normalizeListPositionsRequest(req))
	if err != nil {
		return nil, mapError(err)
	}
	return &databasev1.ListPositionsResponse{Positions: positions}, nil
}

func (s *GRPCService) UpsertStrategy(ctx context.Context, req *databasev1.UpsertStrategyRequest) (*databasev1.UpsertStrategyResponse, error) {
	if req == nil || req.Strategy == nil {
		return nil, status.Error(codes.InvalidArgument, "strategy is required")
	}
	if strings.TrimSpace(req.Strategy.Id) == "" || strings.TrimSpace(req.Strategy.Name) == "" {
		return nil, status.Error(codes.InvalidArgument, "strategy id and name are required")
	}

	strategyMsg, err := s.repository.UpsertStrategy(ctx, req.Strategy)
	if err != nil {
		return nil, mapError(err)
	}
	return &databasev1.UpsertStrategyResponse{Strategy: strategyMsg}, nil
}

func (s *GRPCService) CreateStrategyVersion(ctx context.Context, req *databasev1.CreateStrategyVersionRequest) (*databasev1.CreateStrategyVersionResponse, error) {
	if req == nil || req.Version == nil {
		return nil, status.Error(codes.InvalidArgument, "version is required")
	}
	if strings.TrimSpace(req.Version.StrategyId) == "" || strings.TrimSpace(req.Version.Version) == "" {
		return nil, status.Error(codes.InvalidArgument, "strategy_id and version are required")
	}

	version, err := s.repository.CreateStrategyVersion(ctx, req.Version)
	if err != nil {
		return nil, mapError(err)
	}
	return &databasev1.CreateStrategyVersionResponse{Version: version}, nil
}

func (s *GRPCService) GetStrategyVersion(ctx context.Context, req *databasev1.GetStrategyVersionRequest) (*databasev1.GetStrategyVersionResponse, error) {
	if req == nil || strings.TrimSpace(req.StrategyId) == "" || strings.TrimSpace(req.Version) == "" {
		return nil, status.Error(codes.InvalidArgument, "strategy_id and version are required")
	}

	version, err := s.repository.GetStrategyVersion(ctx, req)
	if err != nil {
		return nil, mapError(err)
	}
	return &databasev1.GetStrategyVersionResponse{Version: version}, nil
}

func (s *GRPCService) GetLatestStrategyVersion(ctx context.Context, req *databasev1.GetLatestStrategyVersionRequest) (*databasev1.GetStrategyVersionResponse, error) {
	if req == nil || strings.TrimSpace(req.StrategyId) == "" {
		return nil, status.Error(codes.InvalidArgument, "strategy_id is required")
	}

	version, err := s.repository.GetLatestStrategyVersion(ctx, req)
	if err != nil {
		return nil, mapError(err)
	}
	return &databasev1.GetStrategyVersionResponse{Version: version}, nil
}

func (s *GRPCService) ListStrategies(ctx context.Context, req *databasev1.ListStrategiesRequest) (*databasev1.ListStrategiesResponse, error) {
	strategies, err := s.repository.ListStrategies(ctx, normalizeListStrategiesRequest(req))
	if err != nil {
		return nil, mapError(err)
	}
	return &databasev1.ListStrategiesResponse{Strategies: strategies}, nil
}

func (s *GRPCService) CreateBacktestRun(ctx context.Context, req *databasev1.CreateBacktestRunRequest) (*databasev1.CreateBacktestRunResponse, error) {
	if req == nil || req.Run == nil {
		return nil, status.Error(codes.InvalidArgument, "run is required")
	}
	if strings.TrimSpace(req.Run.RunId) == "" || strings.TrimSpace(req.Run.StrategyId) == "" {
		return nil, status.Error(codes.InvalidArgument, "run_id and strategy_id are required")
	}

	run, err := s.repository.CreateBacktestRun(ctx, req.Run)
	if err != nil {
		return nil, mapError(err)
	}
	return &databasev1.CreateBacktestRunResponse{Run: run}, nil
}

func (s *GRPCService) AppendBacktestFills(ctx context.Context, req *databasev1.AppendBacktestFillsRequest) (*databasev1.AppendBacktestFillsResponse, error) {
	if req == nil || strings.TrimSpace(req.RunId) == "" || len(req.Fills) == 0 {
		return nil, status.Error(codes.InvalidArgument, "run_id and fills are required")
	}

	fills, err := s.repository.AppendBacktestFills(ctx, req.RunId, req.Fills)
	if err != nil {
		return nil, mapError(err)
	}
	return &databasev1.AppendBacktestFillsResponse{Fills: fills}, nil
}

func (s *GRPCService) AppendBacktestEquityPoints(ctx context.Context, req *databasev1.AppendBacktestEquityPointsRequest) (*databasev1.AppendBacktestEquityPointsResponse, error) {
	if req == nil || strings.TrimSpace(req.RunId) == "" || len(req.Points) == 0 {
		return nil, status.Error(codes.InvalidArgument, "run_id and points are required")
	}

	points, err := s.repository.AppendBacktestEquityPoints(ctx, req.RunId, req.Points)
	if err != nil {
		return nil, mapError(err)
	}
	return &databasev1.AppendBacktestEquityPointsResponse{Points: points}, nil
}

func (s *GRPCService) GetBacktestRun(ctx context.Context, req *databasev1.GetBacktestRunRequest) (*databasev1.GetBacktestRunResponse, error) {
	if req == nil || strings.TrimSpace(req.RunId) == "" {
		return nil, status.Error(codes.InvalidArgument, "run_id is required")
	}

	detail, err := s.repository.GetBacktestRun(ctx, req)
	if err != nil {
		return nil, mapError(err)
	}
	return &databasev1.GetBacktestRunResponse{Detail: detail}, nil
}

func (s *GRPCService) ListBacktestRuns(ctx context.Context, req *databasev1.ListBacktestRunsRequest) (*databasev1.ListBacktestRunsResponse, error) {
	runs, err := s.repository.ListBacktestRuns(ctx, normalizeListBacktestRunsRequest(req))
	if err != nil {
		return nil, mapError(err)
	}
	return &databasev1.ListBacktestRunsResponse{Runs: runs}, nil
}

func (s *GRPCService) UpsertLiveRun(ctx context.Context, req *databasev1.UpsertLiveRunRequest) (*databasev1.UpsertLiveRunResponse, error) {
	if req == nil || req.Run == nil {
		return nil, status.Error(codes.InvalidArgument, "run is required")
	}
	if strings.TrimSpace(req.Run.Id) == "" || strings.TrimSpace(req.Run.StrategyId) == "" {
		return nil, status.Error(codes.InvalidArgument, "id and strategy_id are required")
	}

	run, err := s.repository.UpsertLiveRun(ctx, req.Run)
	if err != nil {
		return nil, mapError(err)
	}
	return &databasev1.UpsertLiveRunResponse{Run: run}, nil
}

func (s *GRPCService) AppendLiveRunLogs(ctx context.Context, req *databasev1.AppendLiveRunLogsRequest) (*databasev1.AppendLiveRunLogsResponse, error) {
	if req == nil || strings.TrimSpace(req.RunId) == "" || len(req.Logs) == 0 {
		return nil, status.Error(codes.InvalidArgument, "run_id and logs are required")
	}

	logs, err := s.repository.AppendLiveRunLogs(ctx, req.RunId, req.Logs)
	if err != nil {
		return nil, mapError(err)
	}
	return &databasev1.AppendLiveRunLogsResponse{Logs: logs}, nil
}

func (s *GRPCService) GetLiveRun(ctx context.Context, req *databasev1.GetLiveRunRequest) (*databasev1.GetLiveRunResponse, error) {
	if req == nil || strings.TrimSpace(req.RunId) == "" {
		return nil, status.Error(codes.InvalidArgument, "run_id is required")
	}

	run, err := s.repository.GetLiveRun(ctx, req)
	if err != nil {
		return nil, mapError(err)
	}
	return &databasev1.GetLiveRunResponse{Run: run}, nil
}

func (s *GRPCService) ListLiveRuns(ctx context.Context, req *databasev1.ListLiveRunsRequest) (*databasev1.ListLiveRunsResponse, error) {
	runs, err := s.repository.ListLiveRuns(ctx, normalizeListLiveRunsRequest(req))
	if err != nil {
		return nil, mapError(err)
	}
	return &databasev1.ListLiveRunsResponse{Runs: runs}, nil
}

func (s *GRPCService) UpsertAnalyticsSnapshot(ctx context.Context, req *databasev1.UpsertAnalyticsSnapshotRequest) (*databasev1.UpsertAnalyticsSnapshotResponse, error) {
	if req == nil || req.Snapshot == nil {
		return nil, status.Error(codes.InvalidArgument, "snapshot is required")
	}
	if strings.TrimSpace(req.Snapshot.SnapshotId) == "" || strings.TrimSpace(req.Snapshot.SnapshotType) == "" {
		return nil, status.Error(codes.InvalidArgument, "snapshot_id and snapshot_type are required")
	}

	snapshot, err := s.repository.UpsertAnalyticsSnapshot(ctx, req.Snapshot)
	if err != nil {
		return nil, mapError(err)
	}
	return &databasev1.UpsertAnalyticsSnapshotResponse{Snapshot: snapshot}, nil
}

func (s *GRPCService) ListAnalyticsSnapshots(ctx context.Context, req *databasev1.ListAnalyticsSnapshotsRequest) (*databasev1.ListAnalyticsSnapshotsResponse, error) {
	snapshots, err := s.repository.ListAnalyticsSnapshots(ctx, normalizeListAnalyticsSnapshotsRequest(req))
	if err != nil {
		return nil, mapError(err)
	}
	return &databasev1.ListAnalyticsSnapshotsResponse{Snapshots: snapshots}, nil
}

func (s *GRPCService) Ping(ctx context.Context, _ *emptypb.Empty) (*emptypb.Empty, error) {
	stats := s.repository.Health(ctx)
	if stats["status"] == "down" {
		return nil, status.Error(codes.Unavailable, stats["error"])
	}

	return &emptypb.Empty{}, nil
}

func mapError(err error) error {
	switch {
	case err == nil:
		return nil
	case errors.Is(err, sql.ErrNoRows):
		return status.Error(codes.NotFound, err.Error())
	default:
		if strings.Contains(strings.ToLower(err.Error()), "duplicate key") || strings.Contains(strings.ToLower(err.Error()), "already exists") {
			return status.Error(codes.AlreadyExists, err.Error())
		}
		return status.Error(codes.Internal, err.Error())
	}
}

func normalizeListCandlesRequest(req *databasev1.ListCandlesRequest) *databasev1.ListCandlesRequest {
	if req == nil {
		return &databasev1.ListCandlesRequest{Limit: 500}
	}
	if req.Limit <= 0 || req.Limit > 5000 {
		req.Limit = 500
	}
	return req
}

func normalizeListOrdersRequest(req *databasev1.ListOrdersRequest) *databasev1.ListOrdersRequest {
	if req == nil {
		return &databasev1.ListOrdersRequest{Limit: 100}
	}
	if req.Limit <= 0 || req.Limit > 1000 {
		req.Limit = 100
	}
	return req
}

func normalizeListFillsRequest(req *databasev1.ListFillsRequest) *databasev1.ListFillsRequest {
	if req == nil {
		return &databasev1.ListFillsRequest{Limit: 100}
	}
	if req.Limit <= 0 || req.Limit > 1000 {
		req.Limit = 100
	}
	return req
}

func normalizeListPositionsRequest(req *databasev1.ListPositionsRequest) *databasev1.ListPositionsRequest {
	if req == nil {
		return &databasev1.ListPositionsRequest{Limit: 100}
	}
	if req.Limit <= 0 || req.Limit > 1000 {
		req.Limit = 100
	}
	return req
}

func normalizeListStrategiesRequest(req *databasev1.ListStrategiesRequest) *databasev1.ListStrategiesRequest {
	if req == nil {
		return &databasev1.ListStrategiesRequest{Limit: 100}
	}
	if req.Limit <= 0 || req.Limit > 1000 {
		req.Limit = 100
	}
	return req
}

func normalizeListBacktestRunsRequest(req *databasev1.ListBacktestRunsRequest) *databasev1.ListBacktestRunsRequest {
	if req == nil {
		return &databasev1.ListBacktestRunsRequest{Limit: 100}
	}
	if req.Limit <= 0 || req.Limit > 1000 {
		req.Limit = 100
	}
	return req
}

func normalizeListLiveRunsRequest(req *databasev1.ListLiveRunsRequest) *databasev1.ListLiveRunsRequest {
	if req == nil {
		return &databasev1.ListLiveRunsRequest{Limit: 100}
	}
	if req.Limit <= 0 || req.Limit > 1000 {
		req.Limit = 100
	}
	return req
}

func normalizeListAnalyticsSnapshotsRequest(req *databasev1.ListAnalyticsSnapshotsRequest) *databasev1.ListAnalyticsSnapshotsRequest {
	if req == nil {
		return &databasev1.ListAnalyticsSnapshotsRequest{Limit: 100}
	}
	if req.Limit <= 0 || req.Limit > 1000 {
		req.Limit = 100
	}
	return req
}
