package main

import (
	"context"
	"flag"
	"fmt"
	"log/slog"
	"os"
	"os/signal"
	"syscall"

	"github.com/luoqingciya/NovaDesk/server/internal/adapters/config"
	"github.com/luoqingciya/NovaDesk/server/internal/adapters/httpserver"
	"github.com/luoqingciya/NovaDesk/server/internal/adapters/memory"
	"github.com/luoqingciya/NovaDesk/server/internal/adapters/wsserver"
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
	hub := wsserver.NewHub(svc, cfg.Version, logger)

	if cfg.RelayPublicURL != "" {
		signingKey, err := config.LoadOrCreateSigningKey(cfg.VoucherSigningKeyHex, cfg.VoucherSigningKeyFile)
		if err != nil {
			logger.Error("failed loading voucher signing key", "error", err)
			os.Exit(1)
		}
		hub.WithVoucherIssuer(signingKey, cfg.RelayPublicURL, cfg.VoucherTTL)
		logger.Info("relay voucher issuer enabled", "relay_url", cfg.RelayPublicURL)
	}

	ctx, stop := signal.NotifyContext(context.Background(), os.Interrupt, syscall.SIGTERM)
	defer stop()

	hub.StartSweeper(ctx, cfg.CallSweepInterval)

	srv := httpserver.New(
		"signal",
		cfg.ListenAddr,
		cfg.Version,
		logger,
		func(reqCtx context.Context) map[string]any {
			leases, sessions, statsErr := svc.Stats(reqCtx)
			if statsErr != nil {
				return map[string]any{"stats_error": statsErr.Error()}
			}
			return map[string]any{
				"active_leases":   leases,
				"active_sessions": sessions,
			}
		},
	)
	srv.Handle("/ws/v1", hub)

	if err := srv.Run(ctx, cfg.ShutdownTimeout); err != nil {
		logger.Error("signal server exited with error", "error", err)
		os.Exit(1)
	}
}
