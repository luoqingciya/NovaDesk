package main

import (
	"context"
	"crypto/ed25519"
	"flag"
	"fmt"
	"log/slog"
	"os"
	"os/signal"
	"syscall"
	"time"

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

	logger := slog.New(slog.NewJSONHandler(os.Stdout, &slog.HandlerOptions{Level: config.ParseLogLevel(cfg.LogLevel)}))
	verifyKey, err := config.LoadVerifyKey(cfg.VoucherVerifyKeyHex, cfg.VoucherVerifyKeyFile)
	if err != nil {
		logger.Warn("relay voucher verify key not configured; /ws/relay/v1 will reject until configured", "error", err)
	}
	voucherKeyFingerprint := config.KeyFingerprint(verifyKey)
	limiter := httpserver.NewIPLimiter(cfg.MaxConnsPerIP, cfg.RateLimitPerSec).
		WithTrustedProxies(cfg.TrustedProxies)
	hub := relayws.NewHub(verifyKey, cfg.PairWaitTimeout, cfg.RelayMaxBytesPerSec, logger).
		WithProtection(limiter, cfg.AllowedOrigins)

	ctx, stop := signal.NotifyContext(context.Background(), os.Interrupt, syscall.SIGTERM)
	defer stop()
	hub.StartSweeper(ctx, 30*time.Second)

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
	).WithMetricsProvider(func(_ context.Context) string {
		active, waiting := hub.Stats()
		forwarded, rejected := hub.Metrics()
		return fmt.Sprintf(
			"# HELP novadesk_active_relays Active paired relay sessions.\n# TYPE novadesk_active_relays gauge\nnovadesk_active_relays %d\n"+
				"# HELP novadesk_waiting_peers Relay peers waiting for pairing.\n# TYPE novadesk_waiting_peers gauge\nnovadesk_waiting_peers %d\n"+
				"# HELP novadesk_relay_bytes_forwarded_total Total encrypted bytes forwarded by relay.\n# TYPE novadesk_relay_bytes_forwarded_total counter\nnovadesk_relay_bytes_forwarded_total %d\n"+
				"# HELP novadesk_ws_connections_rejected_total Total rejected WebSocket connections.\n# TYPE novadesk_ws_connections_rejected_total counter\nnovadesk_ws_connections_rejected_total{service=\"relay\"} %d",
			active, waiting, forwarded, rejected,
		)
	}).WithTLS(cfg.TLSCertFile, cfg.TLSKeyFile).WithOnShutdown(hub.CloseAll)
	if len(verifyKey) != ed25519.PublicKeySize {
		srv.SetReady(false)
	}
	srv.Handle("/ws/relay/v1", hub)

	if err := srv.Run(ctx, cfg.ShutdownTimeout); err != nil {
		logger.Error("relay server exited with error", "error", err)
		os.Exit(1)
	}
}
