package main

import (
	"bytes"
	"context"
	"crypto/ed25519"
	"encoding/hex"
	"encoding/json"
	"errors"
	"net"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/gorilla/websocket"
	"github.com/luoqingciya/NovaDesk/server/internal/adapters/memory"
	"github.com/luoqingciya/NovaDesk/server/internal/adapters/wsserver"
	"github.com/luoqingciya/NovaDesk/server/internal/application"
	"github.com/luoqingciya/NovaDesk/server/internal/protocol"
	pb "github.com/luoqingciya/NovaDesk/server/internal/protocol/v1"
)

func desktop(t *testing.T, cfg identity) *websocket.Conn {
	t.Helper()
	ws, _, err := websocket.DefaultDialer.Dial(cfg.URL, nil)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { ws.Close() })
	hello, err := exchange(ws, &pb.Envelope{Payload: &pb.Envelope_Hello{Hello: &pb.Hello{MinProtocolVersion: 1, MaxProtocolVersion: 1}}}, time.Second)
	if err != nil {
		t.Fatal(err)
	}
	nonce := hello.GetHelloAck().GetChallengeNonce()
	seed, _ := hex.DecodeString(cfg.Seed)
	key := ed25519.NewKeyFromSeed(seed)
	reply, err := exchange(ws, &pb.Envelope{Payload: &pb.Envelope_RegisterRequest{RegisterRequest: &pb.RegisterRequest{
		PublicKey: key.Public().(ed25519.PublicKey), DeviceId: cfg.ID, Nonce: nonce, ProofSignature: ed25519.Sign(key, protocol.RegisterTranscript(cfg.ID, nonce)),
		Capabilities: &pb.DeviceCapabilities{CanHost: true, CanControl: true, Platform: "linux"},
	}}}, time.Second)
	if err != nil || !reply.GetRegisterResponse().GetAccepted() {
		t.Fatalf("desktop login %v %v", reply, err)
	}
	return ws
}

func TestBootHandoffAndRevocation(t *testing.T) {
	store := memory.NewStore()
	service := application.NewSignalService(store, store, 3*time.Second)
	server := httptest.NewServer(wsserver.NewHub(service, "test", nil))
	defer server.Close()
	cfg := identity{ID: "987654321", Seed: strings.Repeat("ab", 32), URL: "ws" + strings.TrimPrefix(server.URL, "http")}
	path := filepath.Join(t.TempDir(), "config.json")
	save := func(enabled bool) {
		cfg.Unattended.Enabled = enabled
		bytes, _ := json.Marshal(cfg)
		if err := os.WriteFile(path, bytes, 0600); err != nil {
			t.Fatal(err)
		}
	}
	save(true)
	ctx, cancel := context.WithCancel(context.Background())
	done := make(chan struct{})
	go func() { defer close(done); run(ctx, path) }()
	defer func() { cancel(); <-done }()
	waitFor := func(expected bool) {
		t.Helper()
		end := time.Now().Add(9 * time.Second)
		for time.Now().Before(end) {
			lease, ok, err := service.GetLease(ctx, cfg.ID)
			if err == nil && ok == expected && (!ok || (!lease.Capabilities.CanControl && lease.IsActive(time.Now()))) {
				return
			}
			time.Sleep(25 * time.Millisecond)
		}
		t.Fatalf("expected presence %t", expected)
	}
	waitFor(true)
	lease, _, _ := service.GetLease(ctx, cfg.ID)
	time.Sleep(1200 * time.Millisecond)
	after, _, _ := service.GetLease(ctx, cfg.ID)
	if !after.ExpiresAt.After(lease.ExpiresAt) {
		t.Fatal("heartbeat did not extend lease")
	}
	caller := desktop(t, identity{ID: "123456789", Seed: strings.Repeat("cd", 32), URL: cfg.URL})
	call := func(id string) *pb.Envelope {
		return &pb.Envelope{Payload: &pb.Envelope_CallRequest{CallRequest: &pb.CallRequest{
			SessionId: id, CallerDeviceId: "123456789", CalleeDeviceId: cfg.ID, RequestedScope: pb.SessionScope_SESSION_SCOPE_CONTROL,
		}}}
	}
	reply, err := exchange(caller, call("boot-test"), time.Second)
	if err != nil || reply.GetCallResponse().GetReason() != "desktop_not_ready" || reply.GetCallResponse().GetDecision() != pb.CallDecision_CALL_DECISION_REJECT {
		t.Fatalf("pre-login response %v %v", reply, err)
	}
	probe := func(session string) *pb.Envelope {
		return &pb.Envelope{Payload: &pb.Envelope_DesktopQuery{DesktopQuery: &pb.DesktopQuery{
			SessionId: session, ProbeId: "p1", CallerDeviceId: "111222333", PeerPublicKey: make([]byte, 32),
		}}}
	}
	reply, err = exchange(caller, probe("boot-test"), time.Second)
	if err != nil || reply.GetDesktopReply().GetState() != "waiting" || !bytes.Equal(reply.GetDesktopReply().PeerPublicKey, after.PublicKey) {
		t.Fatalf("boot probe %v %v", reply, err)
	}
	reply, err = exchange(caller, call("handoff"), time.Second)
	if err != nil || reply.GetCallResponse().GetReason() != "desktop_not_ready" {
		t.Fatalf("handoff call %v %v", reply, err)
	}
	host := desktop(t, cfg)
	send := func(ws *websocket.Conn, e *pb.Envelope) {
		t.Helper()
		e.MessageId = "probe-check"
		e.ProtocolVersion = 1
		raw, err := protocol.EncodeEnvelope(e)
		if err != nil {
			t.Fatal(err)
		}
		if err = ws.WriteMessage(websocket.BinaryMessage, raw); err != nil {
			t.Fatal(err)
		}
	}
	send(caller, probe("handoff"))
	host.SetReadDeadline(time.Now().Add(time.Second))
	_, queryData, err := host.ReadMessage()
	if err != nil {
		t.Fatal(err)
	}
	query, err := protocol.DecodeAndValidateEnvelope(queryData)
	q := query.GetDesktopQuery()
	callerLease, _, _ := service.GetLease(ctx, "123456789")
	if err != nil || q.GetCallerDeviceId() != "123456789" || !bytes.Equal(q.PeerPublicKey, callerLease.PublicKey) {
		t.Fatalf("caller identity %v %v", query, err)
	}
	send(host, &pb.Envelope{Payload: &pb.Envelope_DesktopReply{DesktopReply: &pb.DesktopReply{
		SessionId: q.SessionId, ProbeId: q.ProbeId, CallerDeviceId: q.CallerDeviceId, State: "ready", PeerPublicKey: make([]byte, 32),
	}}})
	caller.SetReadDeadline(time.Now().Add(time.Second))
	_, responseData, err := caller.ReadMessage()
	if err != nil {
		t.Fatal(err)
	}
	response, err := protocol.DecodeAndValidateEnvelope(responseData)
	if err != nil || response.GetDesktopReply().GetState() != "ready" || !bytes.Equal(response.GetDesktopReply().PeerPublicKey, after.PublicKey) {
		t.Fatalf("desktop probe %v %v", response, err)
	}
	if _, _, err = register(ctx, cfg); !errors.Is(err, busy) {
		t.Fatalf("expected desktop priority: %v", err)
	}
	req := call("desktop-test")
	req.MessageId = "second-call"
	req.ProtocolVersion = 1
	raw, err := protocol.EncodeEnvelope(req)
	if err != nil {
		t.Fatal(err)
	}
	if err = caller.WriteMessage(websocket.BinaryMessage, raw); err != nil {
		t.Fatal(err)
	}
	host.SetReadDeadline(time.Now().Add(time.Second))
	_, data, err := host.ReadMessage()
	if err != nil {
		t.Fatal(err)
	}
	delivered, err := protocol.DecodeAndValidateEnvelope(data)
	if err != nil || delivered.GetCallRequest().GetSessionId() != "desktop-test" {
		t.Fatalf("handoff: %v %v", delivered, err)
	}
	host.Close()
	waitFor(true)
	save(false)
	waitFor(false)
}

func TestMissingOrInvalidConfigDoesNotCreateIdentity(t *testing.T) {
	path := filepath.Join(t.TempDir(), "config.json")
	if _, err := load(path); err == nil {
		t.Fatal("missing config accepted")
	}
	if _, err := os.Stat(path); !os.IsNotExist(err) {
		t.Fatal("service created a config")
	}
	if err := os.WriteFile(path, []byte(`{"unattended":{"enabled":true},"keypair_seed_hex":"00"}`), 0600); err != nil {
		t.Fatal(err)
	}
	if _, err := load(path); err == nil {
		t.Fatal("invalid config accepted")
	}
}

// Drop the actual upgraded socket without stopping the supervisor or changing
// the config. A new registration must restore the same presence-only identity.
func TestPresenceRecoversAfterSocketLoss(t *testing.T) {
	store := memory.NewStore()
	service := application.NewSignalService(store, store, 3*time.Second)
	server := httptest.NewUnstartedServer(wsserver.NewHub(service, "test", nil))
	sockets := make(chan net.Conn, 4)
	server.Config.ConnState = func(conn net.Conn, state http.ConnState) {
		if state == http.StateHijacked {
			select {
			case sockets <- conn:
			default:
				conn.Close()
			}
		}
	}
	server.Start()
	defer server.Close()
	cfg := identity{ID: "987654321", Seed: strings.Repeat("ab", 32), URL: "ws" + strings.TrimPrefix(server.URL, "http")}
	ctx, cancel := context.WithTimeout(context.Background(), 10*time.Second)
	defer cancel()
	stop := start(ctx, cfg)
	defer stop()
	waitSocket := func() net.Conn {
		t.Helper()
		select {
		case conn := <-sockets:
			return conn
		case <-ctx.Done():
			t.Fatal("presence did not reconnect")
			return nil
		}
	}
	waitLease := func(online bool) []byte {
		t.Helper()
		for ctx.Err() == nil {
			lease, ok, err := service.GetLease(ctx, cfg.ID)
			if err != nil {
				t.Fatal(err)
			}
			if ok == online {
				if !online {
					return nil
				}
				if lease.Capabilities.CanControl || !lease.Capabilities.CanHost || !lease.IsActive(time.Now()) {
					t.Fatal("unexpected presence lease")
				}
				return lease.PublicKey
			}
			time.Sleep(10 * time.Millisecond)
		}
		t.Fatalf("waiting for online=%t", online)
		return nil
	}
	first := waitSocket()
	key := waitLease(true)
	if err := first.Close(); err != nil {
		t.Fatal(err)
	}
	waitLease(false)
	second := waitSocket()
	defer second.Close()
	if restored := waitLease(true); len(key) != ed25519.PublicKeySize || !bytes.Equal(restored, key) {
		t.Fatal("identity changed after reconnect")
	}
}
