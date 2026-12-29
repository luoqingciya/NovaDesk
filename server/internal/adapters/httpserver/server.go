package httpserver

import (
	"context"
	"crypto/tls"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"log/slog"
	"net"
	"net/http"
	"os"
	"os/signal"
	"strings"
	"sync/atomic"
	"syscall"
	"time"
)

type InfoProvider func(ctx context.Context) map[string]any
type MetricsProvider func(ctx context.Context) string

type Server struct {
	role            string
	version         string
	startedAt       time.Time
	ready           atomic.Bool
	logger          *slog.Logger
	mux             *http.ServeMux
	httpSrv         *http.Server
	tlsCertFile     string
	tlsKeyFile      string
	metricsProvider MetricsProvider
	onShutdown      func()
}

func New(role, addr, version string, logger *slog.Logger, infoProvider InfoProvider) *Server {
	if logger == nil {
		logger = slog.New(slog.NewJSONHandler(os.Stdout, nil))
	}
	s := &Server{
		role:      role,
		version:   version,
		startedAt: time.Now(),
		logger:    logger,
		mux:       http.NewServeMux(),
	}
	s.ready.Store(true)

	s.mux.HandleFunc("GET /healthz", s.handleHealthz)
	s.mux.HandleFunc("GET /readyz", s.handleReadyz)
	s.mux.HandleFunc("GET /metrics", s.handleMetrics)
	s.mux.HandleFunc("GET /info", func(w http.ResponseWriter, r *http.Request) {
		payload := map[string]any{
			"service":        s.role,
			"version":        s.version,
			"uptime_seconds": int64(time.Since(s.startedAt).Seconds()),
		}
		if infoProvider != nil {
			for k, v := range infoProvider(r.Context()) {
				payload[k] = v
			}
		}
		writeJSON(w, http.StatusOK, payload)
	})

	s.httpSrv = &http.Server{
		Addr:              addr,
		Handler:           s.mux,
		ReadHeaderTimeout: 5 * time.Second,
		IdleTimeout:       60 * time.Second,
		MaxHeaderBytes:    16 << 10,
		TLSConfig: &tls.Config{
			MinVersion: tls.VersionTLS12,
		},
	}
	return s
}

func (s *Server) Handler() http.Handler {
	return s.mux
}

func (s *Server) Handle(pattern string, handler http.Handler) {
	s.mux.Handle(pattern, handler)
}

func (s *Server) HandleFunc(pattern string, handler http.HandlerFunc) {
	s.mux.HandleFunc(pattern, handler)
}

// WithTLS configures optional native HTTPS/WSS termination using a local PEM cert & key.
func (s *Server) WithTLS(certFile, keyFile string) *Server {
	s.tlsCertFile = strings.TrimSpace(certFile)
	s.tlsKeyFile = strings.TrimSpace(keyFile)
	return s
}

// WithMetricsProvider registers additional Prometheus text metrics appended on GET /metrics.
func (s *Server) WithMetricsProvider(provider MetricsProvider) *Server {
	s.metricsProvider = provider
	return s
}

// WithOnShutdown registers a callback invoked on graceful shutdown to drain hijacked WebSockets.
func (s *Server) WithOnShutdown(fn func()) *Server {
	s.onShutdown = fn
	return s
}

func (s *Server) SetReady(ready bool) {
	s.ready.Store(ready)
}

func (s *Server) Run(ctx context.Context, shutdownTimeout time.Duration) error {
	if (s.tlsCertFile != "") != (s.tlsKeyFile != "") {
		return errors.New("both NOVADESK_TLS_CERT_FILE and NOVADESK_TLS_KEY_FILE must be set together")
	}
	ln, err := net.Listen("tcp", s.httpSrv.Addr)
	if err != nil {
		return err
	}
	useTLS := s.tlsCertFile != "" && s.tlsKeyFile != ""
	s.logger.Info("service listening", "role", s.role, "addr", ln.Addr().String(), "version", s.version, "tls", useTLS)

	errCh := make(chan error, 1)
	go func() {
		var serveErr error
		if useTLS {
			serveErr = s.httpSrv.ServeTLS(ln, s.tlsCertFile, s.tlsKeyFile)
		} else {
			serveErr = s.httpSrv.Serve(ln)
		}
		if serveErr != nil && !errors.Is(serveErr, http.ErrServerClosed) {
			errCh <- serveErr
		}
		close(errCh)
	}()

	select {
	case serveErr := <-errCh:
		return serveErr
	case <-ctx.Done():
		s.SetReady(false)
		s.logger.Info("shutting down service", "role", s.role)
		if s.onShutdown != nil {
			s.onShutdown()
		}
		shutdownCtx, cancel := context.WithTimeout(context.Background(), shutdownTimeout)
		defer cancel()
		if err := s.httpSrv.Shutdown(shutdownCtx); err != nil {
			return err
		}
		return <-errCh
	}
}

func RunWithSignals(role, addr, version string, shutdownTimeout time.Duration, logger *slog.Logger, infoProvider InfoProvider) error {
	srv := New(role, addr, version, logger, infoProvider)
	return RunWithSignalsServer(srv, shutdownTimeout)
}

func RunWithSignalsServer(srv *Server, shutdownTimeout time.Duration) error {
	ctx, stop := signal.NotifyContext(context.Background(), os.Interrupt, syscall.SIGTERM)
	defer stop()
	return srv.Run(ctx, shutdownTimeout)
}

// Healthcheck performs an HTTP/HTTPS GET against the local /healthz endpoint and returns an error on failure.
func Healthcheck(addr string) error {
	target := addr
	if strings.HasPrefix(target, ":") {
		target = "127.0.0.1" + target
	} else if strings.HasPrefix(target, "0.0.0.0:") {
		target = "127.0.0.1:" + strings.TrimPrefix(target, "0.0.0.0:")
	} else if strings.HasPrefix(target, "[::]:") {
		target = "[::1]:" + strings.TrimPrefix(target, "[::]:")
	}
	useTLS := strings.TrimSpace(os.Getenv("NOVADESK_TLS_CERT_FILE")) != "" &&
		strings.TrimSpace(os.Getenv("NOVADESK_TLS_KEY_FILE")) != ""
	scheme := "http"
	client := &http.Client{Timeout: 3 * time.Second}
	if useTLS {
		scheme = "https"
		client.Transport = &http.Transport{
			TLSClientConfig: &tls.Config{InsecureSkipVerify: true},
		}
	}
	resp, err := client.Get(scheme + "://" + target + "/healthz")
	if err != nil {
		return err
	}
	defer resp.Body.Close()
	if resp.StatusCode != http.StatusOK {
		return errors.New("healthcheck returned non-200 status")
	}
	return nil
}

func (s *Server) handleHealthz(w http.ResponseWriter, _ *http.Request) {
	writeJSON(w, http.StatusOK, map[string]any{
		"status":  "ok",
		"service": s.role,
	})
}

func (s *Server) handleReadyz(w http.ResponseWriter, _ *http.Request) {
	if !s.ready.Load() {
		writeJSON(w, http.StatusServiceUnavailable, map[string]any{
			"status":  "not_ready",
			"service": s.role,
		})
		return
	}
	writeJSON(w, http.StatusOK, map[string]any{
		"status":  "ready",
		"service": s.role,
	})
}

func (s *Server) handleMetrics(w http.ResponseWriter, r *http.Request) {
	w.Header().Set("Content-Type", "text/plain; version=0.0.4; charset=utf-8")
	readyVal := 0
	if s.ready.Load() {
		readyVal = 1
	}
	var b strings.Builder
	fmt.Fprintf(&b, "# HELP novadesk_up Service liveness indicator.\n# TYPE novadesk_up gauge\nnovadesk_up{service=%q} 1\n", s.role)
	fmt.Fprintf(&b, "# HELP novadesk_ready Service readiness indicator.\n# TYPE novadesk_ready gauge\nnovadesk_ready{service=%q} %d\n", s.role, readyVal)
	fmt.Fprintf(&b, "# HELP novadesk_uptime_seconds Process uptime in seconds.\n# TYPE novadesk_uptime_seconds gauge\nnovadesk_uptime_seconds{service=%q} %d\n", s.role, int64(time.Since(s.startedAt).Seconds()))
	if s.metricsProvider != nil {
		if extra := strings.TrimSpace(s.metricsProvider(r.Context())); extra != "" {
			b.WriteString(extra)
			b.WriteByte('\n')
		}
	}
	w.WriteHeader(http.StatusOK)
	_, _ = io.WriteString(w, b.String())
}

func writeJSON(w http.ResponseWriter, status int, data any) {
	w.Header().Set("Content-Type", "application/json")
	w.WriteHeader(status)
	_ = json.NewEncoder(w).Encode(data)
}
