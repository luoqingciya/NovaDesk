package main

import (
	"context"
	"crypto/ed25519"
	"encoding/json"
	"flag"
	"fmt"
	"log/slog"
	"os"
	"os/signal"
	"syscall"
	"time"

	"github.com/luoqingciya/NovaDesk/server/internal/adapters/config"
	"github.com/luoqingciya/NovaDesk/server/internal/adapters/httpserver"
	"github.com/luoqingciya/NovaDesk/server/internal/adapters/memory"
	"github.com/luoqingciya/NovaDesk/server/internal/adapters/stunserver"
	"github.com/luoqingciya/NovaDesk/server/internal/adapters/wsserver"
	"github.com/luoqingciya/NovaDesk/server/internal/application"
)

func main() {
	healthcheck := flag.Bool("healthcheck", false, "run local healthcheck against /healthz and exit")
	genKeysDir := flag.String("gen-keys", "", "generate persistent Ed25519 voucher keypair files into directory and exit")
	flag.Parse()

	if *genKeysDir != "" {
		signingPath, verifyPath, fingerprint, err := config.WriteKeypairFiles(*genKeysDir)
		if err != nil {
			fmt.Fprintln(os.Stderr, err)
			os.Exit(1)
		}
		summary := map[string]string{
			"signing_key_file":        signingPath,
			"verify_key_file":         verifyPath,
			"voucher_key_fingerprint": fingerprint,
		}
		out, _ := json.Marshal(summary)
		fmt.Println(string(out))
		return
	}

	cfg := config.LoadFromEnv(":8080")
	if *healthcheck {
		if err := httpserver.Healthcheck(cfg.ListenAddr); err != nil {
			fmt.Fprintln(os.Stderr, err)
			os.Exit(1)
		}
		return
	}

	logger := slog.New(slog.NewJSONHandler(os.Stdout, &slog.HandlerOptions{Level: config.ParseLogLevel(cfg.LogLevel)}))
	store := memory.NewStore()
	svc := application.NewSignalService(store, store, cfg.LeaseTTL)
	limiter := httpserver.NewIPLimiter(cfg.MaxConnsPerIP, cfg.RateLimitPerSec).
		WithTrustedProxies(cfg.TrustedProxies)
	hub := wsserver.NewHub(svc, cfg.Version, logger).
		WithProtection(limiter, cfg.AllowedOrigins).
		WithStoreCleanup(func(cleanCtx context.Context, now time.Time) {
			store.CleanupExpired(cleanCtx, now)
		})

	var voucherKeyFingerprint string
	if cfg.RelayPublicURL != "" {
		signingKey, err := config.LoadOrCreateSigningKey(cfg.VoucherSigningKeyHex, cfg.VoucherSigningKeyFile)
		if err != nil {
			logger.Error("failed loading voucher signing key", "error", err)
			os.Exit(1)
		}
		voucherKeyFingerprint = config.KeyFingerprint(signingKey.Public().(ed25519.PublicKey))
		hub.WithVoucherIssuer(signingKey, cfg.RelayPublicURL, cfg.VoucherTTL)
		logger.Info("relay voucher issuer enabled", "relay_url", cfg.RelayPublicURL, "voucher_key_fingerprint", voucherKeyFingerprint)
	}

	ctx, stop := signal.NotifyContext(context.Background(), os.Interrupt, syscall.SIGTERM)
	defer stop()

	hub.StartSweeper(ctx, cfg.CallSweepInterval)

	var stunSrv *stunserver.Server
	if cfg.StunListenAddr != "" {
		stunSrv = stunserver.New(cfg.StunListenAddr, logger)
		pc, stunErr := stunSrv.Listen()
		if stunErr != nil {
			logger.Error("failed binding stun UDP responder", "addr", cfg.StunListenAddr, "error", stunErr)
			os.Exit(1)
		}
		go func() {
			if err := stunSrv.ServePacketConn(ctx, pc); err != nil {
				logger.Error("stun responder exited with error", "error", err)
			}
		}()
	}

	tlsEnabled := cfg.TLSCertFile != "" && cfg.TLSKeyFile != ""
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
				"active_leases":           leases,
				"active_sessions":         sessions,
				"voucher_key_fingerprint": voucherKeyFingerprint,
				"stun_listen_addr":        cfg.StunListenAddr,
				"tls_enabled":             tlsEnabled,
			}
		},
	).WithMetricsProvider(func(reqCtx context.Context) string {
		leases, sessions, _ := svc.Stats(reqCtx)
		return fmt.Sprintf(
			"# HELP novadesk_active_leases Active registered device leases.\n# TYPE novadesk_active_leases gauge\nnovadesk_active_leases %d\n"+
				"# HELP novadesk_active_sessions Active signaling sessions.\n# TYPE novadesk_active_sessions gauge\nnovadesk_active_sessions %d\n"+
				"# HELP novadesk_retired_session_ids Retired session IDs currently retained.\n# TYPE novadesk_retired_session_ids gauge\nnovadesk_retired_session_ids %d\n"+
				"# HELP novadesk_stun_requests_total Total STUN binding responses served.\n# TYPE novadesk_stun_requests_total counter\nnovadesk_stun_requests_total %d\n"+
				"# HELP novadesk_ws_connections_rejected_total Total rejected WebSocket connections.\n# TYPE novadesk_ws_connections_rejected_total counter\nnovadesk_ws_connections_rejected_total{service=\"signal\"} %d",
			leases, sessions, store.RetiredSessionCount(), stunSrv.RequestsTotal(), hub.RejectedConnections(),
		)
	}).WithTLS(cfg.TLSCertFile, cfg.TLSKeyFile).WithOnShutdown(hub.CloseAll)
	srv.Handle("/ws/v1", hub)

	if err := srv.Run(ctx, cfg.ShutdownTimeout); err != nil {
		logger.Error("signal server exited with error", "error", err)
		os.Exit(1)
	}
}
