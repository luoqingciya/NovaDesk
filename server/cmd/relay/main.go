package main

import (
	"context"
	"flag"
	"fmt"
	"log/slog"
	"os"

	"github.com/luoqingciya/NovaDesk/server/internal/adapters/config"
	"github.com/luoqingciya/NovaDesk/server/internal/adapters/httpserver"
	"github.com/luoqingciya/NovaDesk/server/internal/adapters/relayws"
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
	verifyKey, err := config.LoadVerifyKey(cfg.VoucherVerifyKeyHex, cfg.VoucherVerifyKeyFile)
	if err != nil {
		logger.Warn("relay voucher verify key not configured; /ws/relay/v1 will reject until configured", "error", err)
	}
	voucherKeyFingerprint := config.KeyFingerprint(verifyKey)
	hub := relayws.NewHub(verifyKey, cfg.PairWaitTimeout, cfg.RelayMaxBytesPerSec, logger)

	tlsEnabled := cfg.TLSCertFile != "" && cfg.TLSKeyFile != ""
	srv := httpserver.New(
		"relay",
		cfg.ListenAddr,
		cfg.Version,
		logger,
		func(_ context.Context) map[string]any {
			active, waiting := hub.Stats()
			return map[string]any{
				"active_relays":           active,
				"waiting_peers":           waiting,
				"voucher_key_fingerprint": voucherKeyFingerprint,
				"tls_enabled":             tlsEnabled,
			}
		},
	).WithTLS(cfg.TLSCertFile, cfg.TLSKeyFile)
	srv.Handle("/ws/relay/v1", hub)

	if err := httpserver.RunWithSignalsServer(srv, cfg.ShutdownTimeout); err != nil {
		logger.Error("relay server exited with error", "error", err)
		os.Exit(1)
	}
}
