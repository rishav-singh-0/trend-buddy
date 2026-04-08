package clients

import (
	"context"

	databasev1 "trend-buddy/packages/go/clients/databasev1/trendbuddy/database/v1"

	"google.golang.org/grpc"
	"google.golang.org/grpc/credentials/insecure"
)

func DialDatabase(ctx context.Context, target string, options ...grpc.DialOption) (*grpc.ClientConn, error) {
	if len(options) == 0 {
		options = []grpc.DialOption{grpc.WithTransportCredentials(insecure.NewCredentials())}
	}
	return grpc.DialContext(ctx, target, options...)
}

func NewMarketDataStoreClient(conn grpc.ClientConnInterface) databasev1.MarketDataStoreClient {
	return databasev1.NewMarketDataStoreClient(conn)
}

func NewExecutionStoreClient(conn grpc.ClientConnInterface) databasev1.ExecutionStoreClient {
	return databasev1.NewExecutionStoreClient(conn)
}

func NewStrategyStoreClient(conn grpc.ClientConnInterface) databasev1.StrategyStoreClient {
	return databasev1.NewStrategyStoreClient(conn)
}

func NewBacktestStoreClient(conn grpc.ClientConnInterface) databasev1.BacktestStoreClient {
	return databasev1.NewBacktestStoreClient(conn)
}

func NewLiveRunStoreClient(conn grpc.ClientConnInterface) databasev1.LiveRunStoreClient {
	return databasev1.NewLiveRunStoreClient(conn)
}

func NewAnalyticsStoreClient(conn grpc.ClientConnInterface) databasev1.AnalyticsStoreClient {
	return databasev1.NewAnalyticsStoreClient(conn)
}
