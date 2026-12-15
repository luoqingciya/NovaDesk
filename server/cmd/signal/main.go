package main

import (
	"context"
	"flag"
	"fmt"
	"log/slog"
	"os"

	"github.com/luoqingciya/NovaDesk/server/internal/adapters/config"
	"github.com/luoqingciya/NovaDesk/server/internal/adapters/httpserver"
	"github.com/luoqingciya/NovaDesk/server/internal/adapters/memory"
	"github.com/luoqingciya/NovaDesk/server/internal/application"
)

func main() {
	healthcheck := flag.Bool("healthcheck", false, "run local healthcheck against /healthz and exit")
	flag.Parse()

	cfg := config.LoadFromEnv(":8080")
	if *healthcheck {
		if err := httpserver.Healthcheck(cfg.ListenAddr); err != nil {
			fmt.Fprintln(os.Stderr, err)
			os.Exit(1)
		}
		return
	}

	logger := slog.New(slog.NewJSONHandler(os.Stdout, &slog.HandlerOptions{Level: slog.LevelInfo}))
	store := memory.NewStore()
	svc := application.NewSignalService(store, store, cfg.LeaseTTL)

	err := httpserver.RunWithSignals(
		"signal",
		cfg.ListenAddr,
		cfg.Version,
		cfg.ShutdownTimeout,
		logger,
		func(ctx context.Context) map[string]any {
			leases, sessions, statsErr := svc.Stats(ctx)
			if statsErr != nil {
				return map[string]any{"stats_error": statsErr.Error()}
			}
			return map[string]any{
				"active_leases":   leases,
				"active_sessions": sessions,
			}
		},
	)
	if err != nil {
		logger.Error("signal server exited with error", "error", err)
		os.Exit(1)
	}
}
