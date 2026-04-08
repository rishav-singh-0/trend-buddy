package app

import (
	"context"

	httpcontracts "trend-buddy/packages/go/contracts/http"
	"trend-buddy/packages/go/platform/health"
	"trend-buddy/services/database-service/internal/ports"
)

type Service struct {
	name string
	db   ports.Repository
}

func New(name string, db ports.Repository) *Service {
	return &Service{name: name, db: db}
}

func (s *Service) Health() httpcontracts.HealthResponse {
	details := s.db.Health(context.Background())
	status := "ok"
	if details["status"] == "down" {
		status = "down"
	}

	return httpcontracts.HealthResponse{
		Service: s.name,
		Status:  status,
	}
}

func (s *Service) Ready() httpcontracts.HealthResponse {
	return health.OK(s.name)
}
