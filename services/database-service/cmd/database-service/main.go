package main

import (
	"context"
	"errors"
	"fmt"
	"log"
	"net"
	"net/http"
	"os"
	"os/signal"
	"syscall"
	"time"

	"github.com/soheilhy/cmux"

	"trend-buddy/packages/go/platform/httpx"
	"trend-buddy/services/database-service/internal/adapters/postgres"
	"trend-buddy/services/database-service/internal/app"
	"trend-buddy/services/database-service/internal/config"
	transportgrpc "trend-buddy/services/database-service/internal/transport/grpc"
	transporthttp "trend-buddy/services/database-service/internal/transport/http"
)

func main() {
	cfg := config.Load()
	db, err := postgres.New(cfg.PostgresDSN)
	if err != nil {
		log.Fatalf("initialize postgres repository: %v", err)
	}
	defer func() {
		if closeErr := db.Close(); closeErr != nil {
			log.Printf("close postgres repository: %v", closeErr)
		}
	}()

	ctx := context.Background()
	if len(os.Args) > 1 {
		switch os.Args[1] {
		case "migrate":
			if err = db.RunMigrations(ctx); err != nil {
				log.Fatalf("run migrations: %v", err)
			}
			return
		case "seed":
			if err = db.RunSeeds(ctx); err != nil {
				log.Fatalf("run seeds: %v", err)
			}
			return
		}
	}

	if cfg.AutoMigrate {
		if err = db.RunMigrations(ctx); err != nil {
			log.Fatalf("run migrations: %v", err)
		}
	}
	if cfg.RunSeeds {
		if err = db.RunSeeds(ctx); err != nil {
			log.Fatalf("run seeds: %v", err)
		}
	}

	service := app.New(cfg.ServiceName, db)
	grpcService := app.NewGRPCService(db)
	handler := transporthttp.NewHandler(service)
	httpServer := httpx.NewServer(cfg.Port, handler.RegisterRoutes())
	grpcServer := transportgrpc.NewServer(grpcService)

	listener, err := net.Listen("tcp", fmt.Sprintf(":%d", cfg.Port))
	if err != nil {
		log.Fatalf("listen on %d: %v", cfg.Port, err)
	}

	mux := cmux.New(listener)
	grpcListener := mux.MatchWithWriters(cmux.HTTP2MatchHeaderFieldSendSettings("content-type", "application/grpc"))
	httpListener := mux.Match(cmux.Any())

	errCh := make(chan error, 3)
	go serve("grpc", errCh, func() error { return grpcServer.Serve(grpcListener) })
	go serve("http", errCh, func() error { return httpServer.Serve(httpListener) })
	go serve("cmux", errCh, mux.Serve)

	signalCtx, stop := signal.NotifyContext(context.Background(), syscall.SIGINT, syscall.SIGTERM)
	defer stop()

	select {
	case <-signalCtx.Done():
		log.Println("shutting down database-service")
	case serveErr := <-errCh:
		if serveErr != nil {
			log.Fatalf("database service stopped with error: %v", serveErr)
		}
	}

	shutdownCtx, cancel := context.WithTimeout(context.Background(), time.Duration(cfg.ShutdownGrace)*time.Second)
	defer cancel()

	grpcServer.GracefulStop()
	if err = httpServer.Shutdown(shutdownCtx); err != nil && !errors.Is(err, http.ErrServerClosed) {
		log.Fatalf("shutdown http server: %v", err)
	}
}

func serve(name string, errCh chan<- error, fn func() error) {
	if err := fn(); err != nil && !errors.Is(err, http.ErrServerClosed) {
		errCh <- fmt.Errorf("%s server: %w", name, err)
	}
}
