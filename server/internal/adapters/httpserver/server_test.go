package httpserver

import (
	"context"
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"
)

func TestHealthzReadyzAndInfo(t *testing.T) {
	srv := New("signal", ":0", "0.1.0-m0", nil, nil)

	req := httptest.NewRequest(http.MethodGet, "/healthz", nil)
	rec := httptest.NewRecorder()
	srv.Handler().ServeHTTP(rec, req)
	if rec.Code != http.StatusOK {
		t.Fatalf("expected 200 on /healthz, got %d", rec.Code)
	}

	srv.SetReady(false)
	req = httptest.NewRequest(http.MethodGet, "/readyz", nil)
	rec = httptest.NewRecorder()
	srv.Handler().ServeHTTP(rec, req)
	if rec.Code != http.StatusServiceUnavailable {
		t.Fatalf("expected 503 on /readyz when not ready, got %d", rec.Code)
	}

	srv.SetReady(true)
	req = httptest.NewRequest(http.MethodGet, "/info", nil)
	rec = httptest.NewRecorder()
	srv.Handler().ServeHTTP(rec, req)
	if rec.Code != http.StatusOK {
		t.Fatalf("expected 200 on /info, got %d", rec.Code)
	}
	var body map[string]any
	if err := json.Unmarshal(rec.Body.Bytes(), &body); err != nil {
		t.Fatalf("invalid json response: %v", err)
	}
	if body["service"] != "signal" {
		t.Fatalf("expected service=signal, got %v", body["service"])
	}
}

func TestWithTLSStoresCertPaths(t *testing.T) {
	srv := New("relay", ":0", "0.1.0-Beta.4", nil, nil).WithTLS("/tmp/server.crt", "/tmp/server.key")
	if srv.tlsCertFile != "/tmp/server.crt" || srv.tlsKeyFile != "/tmp/server.key" {
		t.Fatalf("unexpected tls config: cert=%q key=%q", srv.tlsCertFile, srv.tlsKeyFile)
	}
}

func TestMetricsEndpointAndIPLimiterAndOriginChecker(t *testing.T) {
	srv := New("signal", ":0", "0.1.0-Beta.4", nil, nil).WithMetricsProvider(func(_ context.Context) string {
		return "novadesk_active_leases 3"
	})
	req := httptest.NewRequest(http.MethodGet, "/metrics", nil)
	rec := httptest.NewRecorder()
	srv.Handler().ServeHTTP(rec, req)
	if rec.Code != http.StatusOK {
		t.Fatalf("expected 200 on /metrics, got %d", rec.Code)
	}
	body := rec.Body.String()
	if !strings.Contains(body, `novadesk_up{service="signal"} 1`) || !strings.Contains(body, "novadesk_active_leases 3") {
		t.Fatalf("unexpected metrics body:\n%s", body)
	}

	limiter := NewIPLimiter(2, 100)
	r1 := httptest.NewRequest(http.MethodGet, "/ws/v1", nil)
	r1.RemoteAddr = "203.0.113.5:50001"
	ip1, ok := limiter.Acquire(r1)
	if !ok || ip1 != "203.0.113.5" {
		t.Fatalf("expected first acquire to pass")
	}
	ip2, ok := limiter.Acquire(r1)
	if !ok || ip2 != "203.0.113.5" {
		t.Fatalf("expected second acquire to pass")
	}
	if _, ok := limiter.Acquire(r1); ok {
		t.Fatalf("expected third concurrent acquire from same IP to be rejected")
	}
	if limiter.Rejected() != 1 {
		t.Fatalf("expected rejected=1, got %d", limiter.Rejected())
	}
	limiter.Release(ip1)
	if _, ok := limiter.Acquire(r1); !ok {
		t.Fatalf("expected acquire after release to pass")
	}

	check := OriginChecker([]string{"https://desk.example.com"})
	allowedReq := httptest.NewRequest(http.MethodGet, "/ws/v1", nil)
	allowedReq.Header.Set("Origin", "https://desk.example.com")
	if !check(allowedReq) {
		t.Fatal("expected configured origin to pass")
	}
	nativeReq := httptest.NewRequest(http.MethodGet, "/ws/v1", nil)
	if !check(nativeReq) {
		t.Fatal("expected empty Origin (native client) to pass")
	}
	badReq := httptest.NewRequest(http.MethodGet, "/ws/v1", nil)
	badReq.Header.Set("Origin", "https://evil.example")
	if check(badReq) {
		t.Fatal("expected unlisted origin to be rejected")
	}
}
