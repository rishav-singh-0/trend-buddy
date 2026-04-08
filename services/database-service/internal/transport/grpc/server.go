package transportgrpc

import (
	databasev1 "trend-buddy/packages/go/clients/databasev1/trendbuddy/database/v1"
	"trend-buddy/services/database-service/internal/app"

	"google.golang.org/grpc"
	grpcHealth "google.golang.org/grpc/health"
	grpcHealthV1 "google.golang.org/grpc/health/grpc_health_v1"
	"google.golang.org/grpc/reflection"
)

func NewServer(service *app.GRPCService) *grpc.Server {
	server := grpc.NewServer()
	databasev1.RegisterMarketDataStoreServer(server, service)
	databasev1.RegisterExecutionStoreServer(server, service)
	databasev1.RegisterStrategyStoreServer(server, service)
	databasev1.RegisterBacktestStoreServer(server, service)
	databasev1.RegisterLiveRunStoreServer(server, service)
	databasev1.RegisterAnalyticsStoreServer(server, service)

	healthServer := grpcHealth.NewServer()
	healthServer.SetServingStatus("trendbuddy.database.v1", grpcHealthV1.HealthCheckResponse_SERVING)
	grpcHealthV1.RegisterHealthServer(server, healthServer)
	reflection.Register(server)

	return server
}
