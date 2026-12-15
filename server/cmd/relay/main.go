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
	svc := application.NewRelayService(store)

	err := httpserver.RunWithSignals(
		"relay",
		cfg.ListenAddr,
		cfg.Version,
		cfg.ShutdownTimeout,
		logger,
		func(ctx context.Context) map[string]any {
			pending, pendingErr := svc.PendingVouchers(ctx)
			if pendingErr != nil {
				return map[string]any{"stats_error": pendingErr.Error()}
			}
			return map[string]any{
				"pending_vouchers": pending,
			}
		},
	)
	if err != nil {
		logger.Error("relay server exited with error", "error", err)
		os.Exit(1)
	}
}
