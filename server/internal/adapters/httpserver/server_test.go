package httpserver

import (
	"encoding/json"
	"net/http"
	"net/http/httptest"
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
	srv := New("relay", ":0", "0.1.0-Alpha.10", nil, nil).WithTLS("/tmp/server.crt", "/tmp/server.key")
	if srv.tlsCertFile != "/tmp/server.crt" || srv.tlsKeyFile != "/tmp/server.key" {
		t.Fatalf("unexpected tls config: cert=%q key=%q", srv.tlsCertFile, srv.tlsKeyFile)
	}
}
