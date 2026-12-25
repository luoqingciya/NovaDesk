package relayws

import (
	"bytes"
	"crypto/ed25519"
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"
	"time"

	"github.com/gorilla/websocket"
	"github.com/luoqingciya/NovaDesk/server/internal/adapters/httpserver"
	"github.com/luoqingciya/NovaDesk/server/internal/domain"
	"github.com/luoqingciya/NovaDesk/server/internal/protocol"
	protocolv1 "github.com/luoqingciya/NovaDesk/server/internal/protocol/v1"
)

func testRelayKeypair() (ed25519.PublicKey, ed25519.PrivateKey) {
	seed := make([]byte, ed25519.SeedSize)
	for i := range seed {
		seed[i] = byte(i + 5)
	}
	priv := ed25519.NewKeyFromSeed(seed)
	return priv.Public().(ed25519.PublicKey), priv
}

func authRelay(t *testing.T, url, sessionID, deviceID, role, voucher string) (*websocket.Conn, *protocolv1.RelayAuthResponse) {
	t.Helper()
	ws, _, err := websocket.DefaultDialer.Dial(url, nil)
	if err != nil {
		t.Fatalf("dial relay: %v", err)
	}
	req, err := protocol.EncodeEnvelope(&protocolv1.Envelope{
		ProtocolVersion: protocol.ProtocolVersionV1,
		MessageId:       "auth-" + deviceID,
		TimestampMs:     time.Now().UnixMilli(),
		Payload: &protocolv1.Envelope_RelayAuthRequest{
			RelayAuthRequest: &protocolv1.RelayAuthRequest{
				SessionId: sessionID,
				DeviceId:  deviceID,
				Role:      role,
				Voucher:   voucher,
			},
		},
	})
	if err != nil {
		t.Fatalf("encode auth: %v", err)
	}
	if err := ws.WriteMessage(websocket.BinaryMessage, req); err != nil {
		t.Fatalf("write auth: %v", err)
	}
	_ = ws.SetReadDeadline(time.Now().Add(3 * time.Second))
	_, raw, err := ws.ReadMessage()
	if err != nil {
		t.Fatalf("read auth resp: %v", err)
	}
	env, err := protocol.DecodeAndValidateEnvelope(raw)
	if err != nil {
		t.Fatalf("decode auth resp: %v", err)
	}
	return ws, env.GetRelayAuthResponse()
}

func TestRelayHubPairingForwardingReplayAndTimeout(t *testing.T) {
	pub, priv := testRelayKeypair()
	hub := NewHub(pub, 180*time.Millisecond, 10*1024*1024, nil)
	srv := httptest.NewServer(hub)
	defer srv.Close()
	wsURL := "ws" + strings.TrimPrefix(srv.URL, "http")

	exp := time.Now().Add(30 * time.Second).UnixMilli()
	ctrlVoucher, err := domain.SignRelayVoucher(priv, domain.VoucherClaims{
		TokenID:     "tok-c1",
		SessionID:   "sess-r1",
		DeviceID:    "ctrl-01",
		Role:        domain.RoleController,
		ExpiresAtMs: exp,
	})
	if err != nil {
		t.Fatalf("sign ctrl: %v", err)
	}
	hostVoucher, err := domain.SignRelayVoucher(priv, domain.VoucherClaims{
		TokenID:     "tok-h1",
		SessionID:   "sess-r1",
		DeviceID:    "host-01",
		Role:        domain.RoleHost,
		ExpiresAtMs: exp,
	})
	if err != nil {
		t.Fatalf("sign host: %v", err)
	}

	// 1. Tampered voucher rejected
	badWS, badResp := authRelay(t, wsURL, "sess-r1", "ctrl-01", "controller", ctrlVoucher+"x")
	_ = badWS.Close()
	if badResp.Accepted || badResp.ErrorCode != "invalid_voucher" {
		t.Fatalf("expected invalid_voucher, got %+v", badResp)
	}

	// 2. Concurrent pairing + blind ciphertext forwarding
	type authResult struct {
		ws   *websocket.Conn
		resp *protocolv1.RelayAuthResponse
	}
	ctrlCh := make(chan authResult, 1)
	go func() {
		ws, resp := authRelay(t, wsURL, "sess-r1", "ctrl-01", "controller", ctrlVoucher)
		ctrlCh <- authResult{ws: ws, resp: resp}
	}()
	hostWS, hostResp := authRelay(t, wsURL, "sess-r1", "host-01", "host", hostVoucher)
	ctrlRes := <-ctrlCh
	ctrlWS := ctrlRes.ws
	if !ctrlRes.resp.Accepted || !ctrlRes.resp.Paired || !hostResp.Accepted || !hostResp.Paired {
		t.Fatalf("expected paired responses, ctrl=%+v host=%+v", ctrlRes.resp, hostResp)
	}

	// Blind ciphertext forwarding host -> controller
	ciphertext := []byte{0xde, 0xad, 0xbe, 0xef, 1, 2, 3, 4}
	if err := hostWS.WriteMessage(websocket.BinaryMessage, ciphertext); err != nil {
		t.Fatalf("write ciphertext: %v", err)
	}
	_ = ctrlWS.SetReadDeadline(time.Now().Add(2 * time.Second))
	_, gotFrame, err := ctrlWS.ReadMessage()
	if err != nil || !bytes.Equal(gotFrame, ciphertext) {
		t.Fatalf("expected identical ciphertext frame, err=%v got=%v", err, gotFrame)
	}

	// 3. Replay of already-consumed voucher must fail
	replayWS, replayResp := authRelay(t, wsURL, "sess-r1", "ctrl-01", "controller", ctrlVoucher)
	_ = replayWS.Close()
	if replayResp.Accepted || replayResp.ErrorCode != "voucher_replayed" {
		t.Fatalf("expected voucher_replayed, got %+v", replayResp)
	}

	// 4. Disconnecting host closes controller and cleans stats
	_ = hostWS.Close()
	_ = ctrlWS.SetReadDeadline(time.Now().Add(2 * time.Second))
	if _, _, err := ctrlWS.ReadMessage(); err == nil {
		t.Fatal("expected controller stream to close after host disconnected")
	}
	_ = ctrlWS.Close()

	// Wait briefly for cleanup
	time.Sleep(30 * time.Millisecond)
	active, waiting := hub.Stats()
	if active != 0 || waiting != 0 {
		t.Fatalf("expected 0 active/waiting after disconnect, got active=%d waiting=%d", active, waiting)
	}

	// 5. Unpaired peer times out cleanly
	soloVoucher, _ := domain.SignRelayVoucher(priv, domain.VoucherClaims{
		TokenID:     "tok-solo",
		SessionID:   "sess-solo",
		DeviceID:    "ctrl-01",
		Role:        domain.RoleController,
		ExpiresAtMs: time.Now().Add(30 * time.Second).UnixMilli(),
	})
	soloWS, soloResp := authRelay(t, wsURL, "sess-solo", "ctrl-01", "controller", soloVoucher)
	_ = soloWS.Close()
	if soloResp.Accepted || soloResp.ErrorCode != "pair_timeout" {
		t.Fatalf("expected pair_timeout, got %+v", soloResp)
	}
}

func TestRelayHubReapsSilentDeadPeer(t *testing.T) {
	pub, priv := testRelayKeypair()
	hub := NewHub(pub, time.Second, 10*1024*1024, nil)
	hub.pingInterval = 40 * time.Millisecond
	hub.pongWait = 120 * time.Millisecond
	srv := httptest.NewServer(hub)
	defer srv.Close()
	wsURL := "ws" + strings.TrimPrefix(srv.URL, "http")

	exp := time.Now().Add(30 * time.Second).UnixMilli()
	ctrlVoucher, _ := domain.SignRelayVoucher(priv, domain.VoucherClaims{
		TokenID:     "tok-dead-c",
		SessionID:   "sess-dead",
		DeviceID:    "ctrl-dead",
		Role:        domain.RoleController,
		ExpiresAtMs: exp,
	})
	hostVoucher, _ := domain.SignRelayVoucher(priv, domain.VoucherClaims{
		TokenID:     "tok-dead-h",
		SessionID:   "sess-dead",
		DeviceID:    "host-dead",
		Role:        domain.RoleHost,
		ExpiresAtMs: exp,
	})

	type authResult struct {
		ws   *websocket.Conn
		resp *protocolv1.RelayAuthResponse
	}
	ctrlCh := make(chan authResult, 1)
	go func() {
		ws, resp := authRelay(t, wsURL, "sess-dead", "ctrl-dead", "controller", ctrlVoucher)
		ctrlCh <- authResult{ws: ws, resp: resp}
	}()
	hostWS, hostResp := authRelay(t, wsURL, "sess-dead", "host-dead", "host", hostVoucher)
	ctrlRes := <-ctrlCh
	defer hostWS.Close()
	defer ctrlRes.ws.Close()
	if !ctrlRes.resp.Accepted || !hostResp.Accepted {
		t.Fatalf("expected pairing success, ctrl=%+v host=%+v", ctrlRes.resp, hostResp)
	}

	// Neither side reads/answers pings, so the hub must reap the session promptly.
	deadline := time.Now().Add(1500 * time.Millisecond)
	for time.Now().Before(deadline) {
		active, waiting := hub.Stats()
		if active == 0 && waiting == 0 {
			return
		}
		time.Sleep(25 * time.Millisecond)
	}
	active, waiting := hub.Stats()
	t.Fatalf("expected dead relay session to be reaped, got active=%d waiting=%d", active, waiting)
}

func TestRelayHubRateLimiterAndByteLimiterCancel(t *testing.T) {
	pub, _ := testRelayKeypair()
	limiter := httpserver.NewIPLimiter(1, 100)
	hub := NewHub(pub, time.Second, 1024, nil).WithProtection(limiter, nil)

	// Consume the single IP slot so next ServeHTTP hits HTTP 429
	dummyReq := httptest.NewRequest(http.MethodGet, "/ws/relay/v1", nil)
	dummyReq.RemoteAddr = "198.51.100.7:12345"
	ip, ok := limiter.Acquire(dummyReq)
	if !ok {
		t.Fatal("expected initial acquire to succeed")
	}
	defer limiter.Release(ip)

	rec := httptest.NewRecorder()
	hub.ServeHTTP(rec, dummyReq)
	if rec.Code != http.StatusTooManyRequests {
		t.Fatalf("expected 429 Too Many Requests, got %d", rec.Code)
	}
	if _, rejected := hub.Metrics(); rejected == 0 {
		t.Fatalf("expected rejected connections > 0")
	}

	// Verify byteLimiter.wait returns immediately when done is closed
	bl := newByteLimiter(10) // 10 B/s -> would otherwise sleep many seconds
	done := make(chan struct{})
	stopCh := make(chan struct{})
	close(done)
	started := time.Now()
	// Drain initial burst first so wait must sleep unless cancelled
	if !bl.wait(stopCh, stopCh, maxRelayPacket) {
		t.Fatal("expected initial burst to succeed")
	}
	if bl.wait(done, stopCh, 1000) {
		t.Fatal("expected wait to abort when done is closed")
	}
	if time.Since(started) > 100*time.Millisecond {
		t.Fatalf("byteLimiter.wait did not cancel promptly: %v", time.Since(started))
	}
}
