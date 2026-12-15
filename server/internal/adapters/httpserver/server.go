package httpserver

import (
	"context"
	"encoding/json"
	"errors"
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

type Server struct {
	role      string
	version   string
	startedAt time.Time
	ready     atomic.Bool
	logger    *slog.Logger
	mux       *http.ServeMux
	httpSrv   *http.Server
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

func (s *Server) SetReady(ready bool) {
	s.ready.Store(ready)
}

func (s *Server) Run(ctx context.Context, shutdownTimeout time.Duration) error {
	ln, err := net.Listen("tcp", s.httpSrv.Addr)
	if err != nil {
		return err
	}
	s.logger.Info("service listening", "role", s.role, "addr", ln.Addr().String(), "version", s.version)

	errCh := make(chan error, 1)
	go func() {
		if serveErr := s.httpSrv.Serve(ln); serveErr != nil && !errors.Is(serveErr, http.ErrServerClosed) {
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

// Healthcheck performs an HTTP GET against the local /healthz endpoint and returns an error on failure.
func Healthcheck(addr string) error {
	target := addr
	if strings.HasPrefix(target, ":") {
		target = "127.0.0.1" + target
	} else if strings.HasPrefix(target, "0.0.0.0:") {
		target = "127.0.0.1:" + strings.TrimPrefix(target, "0.0.0.0:")
	}
	client := &http.Client{Timeout: 3 * time.Second}
	resp, err := client.Get("http://" + target + "/healthz")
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

func writeJSON(w http.ResponseWriter, status int, data any) {
	w.Header().Set("Content-Type", "application/json")
	w.WriteHeader(status)
	_ = json.NewEncoder(w).Encode(data)
}
