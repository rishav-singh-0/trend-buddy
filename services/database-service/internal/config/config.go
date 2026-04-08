package config

import platformconfig "trend-buddy/packages/go/platform/config"

type RetentionConfig struct {
	CandleIntradayDays int
	CandleDailyDays    int
	LiveRunLogDays     int
	AnalyticsDays      int
}

type Config struct {
	Port          int
	ServiceName   string
	PostgresDSN   string
	AutoMigrate   bool
	RunSeeds      bool
	Retention     RetentionConfig
	ShutdownGrace int
}

func Load() Config {
	return Config{
		Port:        platformconfig.Int("DATABASE_SERVICE_PORT", 8083),
		ServiceName: "database-service",
		PostgresDSN: platformconfig.String("DATABASE_SERVICE_POSTGRES_DSN", "postgres://trendbuddy:trendbuddy@postgres:5432/trendbuddy?sslmode=disable"),
		AutoMigrate: platformconfig.Bool("DATABASE_SERVICE_RUN_MIGRATIONS", true),
		RunSeeds:    platformconfig.Bool("DATABASE_SERVICE_RUN_SEEDS", false),
		Retention: RetentionConfig{
			CandleIntradayDays: platformconfig.Int("DATABASE_RETENTION_CANDLES_INTRADAY_DAYS", 365),
			CandleDailyDays:    platformconfig.Int("DATABASE_RETENTION_CANDLES_DAILY_DAYS", 3650),
			LiveRunLogDays:     platformconfig.Int("DATABASE_RETENTION_LIVE_RUN_LOG_DAYS", 90),
			AnalyticsDays:      platformconfig.Int("DATABASE_RETENTION_ANALYTICS_DAYS", 365),
		},
		ShutdownGrace: platformconfig.Int("DATABASE_SERVICE_SHUTDOWN_GRACE_SECONDS", 5),
	}
}
