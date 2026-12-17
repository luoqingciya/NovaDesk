package wsserver

import (
	"context"
	"crypto/ed25519"
	"net/http/httptest"
	"strings"
	"testing"
	"time"

	"github.com/gorilla/websocket"
	"github.com/luoqingciya/NovaDesk/server/internal/adapters/memory"
	"github.com/luoqingciya/NovaDesk/server/internal/application"
	"github.com/luoqingciya/NovaDesk/server/internal/domain"
	"github.com/luoqingciya/NovaDesk/server/internal/protocol"
	protocolv1 "github.com/luoqingciya/NovaDesk/server/internal/protocol/v1"
)

func testKey(seedByte byte) (ed25519.PublicKey, ed25519.PrivateKey) {
	seed := make([]byte, ed25519.SeedSize)
	for i := range seed {
		seed[i] = seedByte + byte(i)
	}
	priv := ed25519.NewKeyFromSeed(seed)
	return priv.Public().(ed25519.PublicKey), priv
}

func dialWS(t *testing.T, url string) *websocket.Conn {
	t.Helper()
	ws, _, err := websocket.DefaultDialer.Dial(url, nil)
	if err != nil {
		t.Fatalf("dial ws: %v", err)
	}
	return ws
}

func sendEnv(t *testing.T, ws *websocket.Conn, env *protocolv1.Envelope) {
	t.Helper()
	raw, err := protocol.EncodeEnvelope(env)
	if err != nil {
		t.Fatalf("encode: %v", err)
	}
	if err := ws.WriteMessage(websocket.BinaryMessage, raw); err != nil {
		t.Fatalf("ws write: %v", err)
	}
}

func recvEnv(t *testing.T, ws *websocket.Conn) *protocolv1.Envelope {
	t.Helper()
	_ = ws.SetReadDeadline(time.Now().Add(3 * time.Second))
	_, raw, err := ws.ReadMessage()
	if err != nil {
		t.Fatalf("ws read: %v", err)
	}
	env, err := protocol.DecodeAndValidateEnvelope(raw)
	if err != nil {
		t.Fatalf("decode: %v", err)
	}
	return env
}

func registerClient(t *testing.T, wsURL, deviceID, platform string, canHost bool, seed byte) *websocket.Conn {
	t.Helper()
	ws := dialWS(t, wsURL)
	sendEnv(t, ws, &protocolv1.Envelope{
		ProtocolVersion: protocol.ProtocolVersionV1,
		MessageId:       "hello-" + deviceID,
		TimestampMs:     time.Now().UnixMilli(),
		Payload: &protocolv1.Envelope_Hello{
			Hello: &protocolv1.Hello{
				MinProtocolVersion: 1,
				MaxProtocolVersion: 1,
				ClientVersion:      "0.1.0-m1",
			},
		},
	})
	ack := recvEnv(t, ws).GetHelloAck()
	if ack == nil || !ack.Accepted || ack.ChallengeNonce == "" {
		t.Fatalf("unexpected hello ack: %+v", ack)
	}
	pk, priv := testKey(seed)
	sig := ed25519.Sign(priv, domain.RegisterTranscript(deviceID, ack.ChallengeNonce))
	sendEnv(t, ws, &protocolv1.Envelope{
		ProtocolVersion: protocol.ProtocolVersionV1,
		MessageId:       "reg-" + deviceID,
		TimestampMs:     time.Now().UnixMilli(),
		Payload: &protocolv1.Envelope_RegisterRequest{
			RegisterRequest: &protocolv1.RegisterRequest{
				DeviceId:  deviceID,
				PublicKey: pk,
				Capabilities: &protocolv1.DeviceCapabilities{
					CanControl: true,
					CanHost:    canHost,
					Platform:   platform,
				},
				Nonce:          ack.ChallengeNonce,
				ProofSignature: sig,
			},
		},
	})
	regResp := recvEnv(t, ws).GetRegisterResponse()
	if regResp == nil || !regResp.Accepted {
		t.Fatalf("register failed for %s: %+v", deviceID, regResp)
	}
	return ws
}

func TestWebSocketSignalingFlows(t *testing.T) {
	ctx, cancel := context.WithCancel(context.Background())
	defer cancel()

	store := memory.NewStore()
	svc := application.NewSignalService(store, store, 30*time.Second)
	hub := NewHub(svc, "0.1.0-m1", nil)
	hub.StartSweeper(ctx, 30*time.Millisecond)

	srv := httptest.NewServer(hub)
	defer srv.Close()
	wsURL := "ws" + strings.TrimPrefix(srv.URL, "http")

	ctrl := registerClient(t, wsURL, "ctrl-01", "android", false, 1)
	defer ctrl.Close()
	host := registerClient(t, wsURL, "host-01", "linux", true, 50)
	defer host.Close()

	// 1. Bad signature rejected
	badWS := dialWS(t, wsURL)
	defer badWS.Close()
	sendEnv(t, badWS, &protocolv1.Envelope{
		ProtocolVersion: protocol.ProtocolVersionV1,
		MessageId:       "bad-hello",
		Payload:         &protocolv1.Envelope_Hello{Hello: &protocolv1.Hello{MinProtocolVersion: 1, MaxProtocolVersion: 1}},
	})
	badAck := recvEnv(t, badWS).GetHelloAck()
	pkBad, _ := testKey(90)
	sendEnv(t, badWS, &protocolv1.Envelope{
		ProtocolVersion: protocol.ProtocolVersionV1,
		MessageId:       "bad-reg",
		Payload: &protocolv1.Envelope_RegisterRequest{
			RegisterRequest: &protocolv1.RegisterRequest{
				DeviceId:       "evil-01",
				PublicKey:      pkBad,
				Capabilities:   &protocolv1.DeviceCapabilities{CanControl: true, CanHost: true, Platform: "linux"},
				Nonce:          badAck.ChallengeNonce,
				ProofSignature: make([]byte, 64),
			},
		},
	})
	if regResp := recvEnv(t, badWS).GetRegisterResponse(); regResp == nil || regResp.Accepted || regResp.ErrorCode != "invalid_signature" {
		t.Fatalf("expected invalid_signature, got %+v", regResp)
	}

	// 2. Duplicate message_id rejected
	sendEnv(t, ctrl, &protocolv1.Envelope{
		ProtocolVersion: protocol.ProtocolVersionV1,
		MessageId:       "hb-dup",
		Payload:         &protocolv1.Envelope_HeartbeatRequest{HeartbeatRequest: &protocolv1.HeartbeatRequest{DeviceId: "ctrl-01"}},
	})
	if recvEnv(t, ctrl).GetHeartbeatResponse() == nil {
		t.Fatal("expected heartbeat response")
	}
	sendEnv(t, ctrl, &protocolv1.Envelope{
		ProtocolVersion: protocol.ProtocolVersionV1,
		MessageId:       "hb-dup",
		Payload:         &protocolv1.Envelope_HeartbeatRequest{HeartbeatRequest: &protocolv1.HeartbeatRequest{DeviceId: "ctrl-01"}},
	})
	if errNotice := recvEnv(t, ctrl).GetErrorNotice(); errNotice == nil || errNotice.Code != "duplicate_message" {
		t.Fatalf("expected duplicate_message error notice, got %+v", errNotice)
	}

	// 3. Call android as host -> hosting_not_supported
	sendEnv(t, host, &protocolv1.Envelope{
		ProtocolVersion: protocol.ProtocolVersionV1,
		MessageId:       "call-android",
		Payload: &protocolv1.Envelope_CallRequest{
			CallRequest: &protocolv1.CallRequest{
				SessionId:      "sess-and",
				CallerDeviceId: "host-01",
				CalleeDeviceId: "ctrl-01",
				RequestedScope: protocolv1.SessionScope_SESSION_SCOPE_VIEW_ONLY,
			},
		},
	})
	if errNotice := recvEnv(t, host).GetErrorNotice(); errNotice == nil || errNotice.Code != "hosting_not_supported" {
		t.Fatalf("expected hosting_not_supported, got %+v", errNotice)
	}

	// 4. Call timeout sweeper sends END_REASON_TIMEOUT to both peers
	sendEnv(t, ctrl, &protocolv1.Envelope{
		ProtocolVersion: protocol.ProtocolVersionV1,
		MessageId:       "call-timeout",
		Payload: &protocolv1.Envelope_CallRequest{
			CallRequest: &protocolv1.CallRequest{
				SessionId:      "sess-to",
				CallerDeviceId: "ctrl-01",
				CalleeDeviceId: "host-01",
				RequestedScope: protocolv1.SessionScope_SESSION_SCOPE_CONTROL,
				ExpiresAtMs:    time.Now().Add(80 * time.Millisecond).UnixMilli(),
			},
		},
	})
	if req := recvEnv(t, host).GetCallRequest(); req == nil || req.SessionId != "sess-to" {
		t.Fatalf("expected forwarded call request, got %+v", req)
	}
	if endC := recvEnv(t, ctrl).GetSessionEnd(); endC == nil || endC.Reason != protocolv1.EndReason_END_REASON_TIMEOUT {
		t.Fatalf("expected timeout session_end on caller, got %+v", endC)
	}
	if endH := recvEnv(t, host).GetSessionEnd(); endH == nil || endH.Reason != protocolv1.EndReason_END_REASON_TIMEOUT {
		t.Fatalf("expected timeout session_end on host, got %+v", endH)
	}

	// 5. Happy path call -> accept -> disconnect triggers END_REASON_PEER_OFFLINE
	sendEnv(t, ctrl, &protocolv1.Envelope{
		ProtocolVersion: protocol.ProtocolVersionV1,
		MessageId:       "call-ok",
		Payload: &protocolv1.Envelope_CallRequest{
			CallRequest: &protocolv1.CallRequest{
				SessionId:      "sess-ok",
				CallerDeviceId: "ctrl-01",
				CalleeDeviceId: "host-01",
				RequestedScope: protocolv1.SessionScope_SESSION_SCOPE_CONTROL,
				ExpiresAtMs:    time.Now().Add(10 * time.Second).UnixMilli(),
			},
		},
	})
	forwarded := recvEnv(t, host).GetCallRequest()
	if forwarded == nil || len(forwarded.CallerPublicKey) != ed25519.PublicKeySize {
		t.Fatalf("expected caller public key attached on forwarded call")
	}
	sendEnv(t, host, &protocolv1.Envelope{
		ProtocolVersion: protocol.ProtocolVersionV1,
		MessageId:       "resp-ok",
		Payload: &protocolv1.Envelope_CallResponse{
			CallResponse: &protocolv1.CallResponse{
				SessionId:    "sess-ok",
				Decision:     protocolv1.CallDecision_CALL_DECISION_ACCEPT_CONTROL,
				GrantedScope: protocolv1.SessionScope_SESSION_SCOPE_CONTROL,
			},
		},
	})
	resp := recvEnv(t, ctrl).GetCallResponse()
	if resp == nil || resp.Decision != protocolv1.CallDecision_CALL_DECISION_ACCEPT_CONTROL {
		t.Fatalf("expected accept control response, got %+v", resp)
	}
	if len(resp.CalleePublicKey) != ed25519.PublicKeySize {
		t.Fatalf("expected callee public key attached on call response, got %d bytes", len(resp.CalleePublicKey))
	}

	_ = host.Close()
	if endOffline := recvEnv(t, ctrl).GetSessionEnd(); endOffline == nil || endOffline.Reason != protocolv1.EndReason_END_REASON_PEER_OFFLINE {
		t.Fatalf("expected peer_offline on disconnect, got %+v", endOffline)
	}
}

func TestCandidateOfferForwardingAndGuards(t *testing.T) {
	store := memory.NewStore()
	svc := application.NewSignalService(store, store, 30*time.Second)
	hub := NewHub(svc, "0.1.0-m4", nil)
	ctx, cancel := context.WithCancel(context.Background())
	defer cancel()
	hub.StartSweeper(ctx, 20*time.Millisecond)

	srv := httptest.NewServer(hub)
	defer srv.Close()
	wsURL := "ws" + strings.TrimPrefix(srv.URL, "http")

	ctrl := registerClient(t, wsURL, "ctrl-01", "android", false, 10)
	defer ctrl.Close()
	host := registerClient(t, wsURL, "host-01", "linux", true, 20)
	defer host.Close()
	other := registerClient(t, wsURL, "other-01", "linux", true, 30)
	defer other.Close()

	// 1. CallRequest -> pending session rejects CandidateOffer with session_not_active
	sendEnv(t, ctrl, &protocolv1.Envelope{
		ProtocolVersion: protocol.ProtocolVersionV1,
		MessageId:       "call-cand-1",
		Payload: &protocolv1.Envelope_CallRequest{
			CallRequest: &protocolv1.CallRequest{
				SessionId:      "sess-cand",
				CallerDeviceId: "ctrl-01",
				CalleeDeviceId: "host-01",
				RequestedScope: protocolv1.SessionScope_SESSION_SCOPE_CONTROL,
				ExpiresAtMs:    time.Now().Add(10 * time.Second).UnixMilli(),
			},
		},
	})
	_ = recvEnv(t, host).GetCallRequest()

	sendEnv(t, host, &protocolv1.Envelope{
		ProtocolVersion: protocol.ProtocolVersionV1,
		MessageId:       "cand-pending",
		Payload: &protocolv1.Envelope_CandidateOffer{
			CandidateOffer: &protocolv1.CandidateOffer{
				SessionId:       "sess-cand",
				SenderDeviceId:  "host-01",
				DirectTimeoutMs: 2000,
			},
		},
	})
	if errNotice := recvEnv(t, host).GetErrorNotice(); errNotice == nil || errNotice.Code != "session_not_active" {
		t.Fatalf("expected session_not_active on pending session, got %+v", errNotice)
	}

	// 2. Accept session -> active session forwards CandidateOffer both directions
	sendEnv(t, host, &protocolv1.Envelope{
		ProtocolVersion: protocol.ProtocolVersionV1,
		MessageId:       "resp-cand-1",
		Payload: &protocolv1.Envelope_CallResponse{
			CallResponse: &protocolv1.CallResponse{
				SessionId:    "sess-cand",
				Decision:     protocolv1.CallDecision_CALL_DECISION_ACCEPT_CONTROL,
				GrantedScope: protocolv1.SessionScope_SESSION_SCOPE_CONTROL,
			},
		},
	})
	_ = recvEnv(t, ctrl).GetCallResponse()

	sendEnv(t, host, &protocolv1.Envelope{
		ProtocolVersion: protocol.ProtocolVersionV1,
		MessageId:       "cand-h2c",
		Payload: &protocolv1.Envelope_CandidateOffer{
			CandidateOffer: &protocolv1.CandidateOffer{
				SessionId:      "sess-cand",
				SenderDeviceId: "host-01",
				Candidates: []*protocolv1.DirectCandidate{
					{
						Ip:        "127.0.0.1",
						Port:      45001,
						Transport: "tcp",
						Kind:      protocolv1.CandidateKind_CANDIDATE_KIND_HOST,
						Priority:  100,
					},
				},
				DirectTimeoutMs: 1500,
			},
		},
	})
	fwdCtrl := recvEnv(t, ctrl).GetCandidateOffer()
	if fwdCtrl == nil || len(fwdCtrl.Candidates) != 1 || fwdCtrl.Candidates[0].Port != 45001 {
		t.Fatalf("expected forwarded host candidate offer on controller, got %+v", fwdCtrl)
	}

	sendEnv(t, ctrl, &protocolv1.Envelope{
		ProtocolVersion: protocol.ProtocolVersionV1,
		MessageId:       "cand-c2h",
		Payload: &protocolv1.Envelope_CandidateOffer{
			CandidateOffer: &protocolv1.CandidateOffer{
				SessionId:      "sess-cand",
				SenderDeviceId: "ctrl-01",
			},
		},
	})
	fwdHost := recvEnv(t, host).GetCandidateOffer()
	if fwdHost == nil || fwdHost.SenderDeviceId != "ctrl-01" || len(fwdHost.Candidates) != 0 {
		t.Fatalf("expected forwarded empty candidate offer on host, got %+v", fwdHost)
	}

	// 3. Spoofed sender_device_id or non-participant device rejected with unauthorized
	sendEnv(t, other, &protocolv1.Envelope{
		ProtocolVersion: protocol.ProtocolVersionV1,
		MessageId:       "cand-spoof",
		Payload: &protocolv1.Envelope_CandidateOffer{
			CandidateOffer: &protocolv1.CandidateOffer{
				SessionId:      "sess-cand",
				SenderDeviceId: "host-01",
			},
		},
	})
	if errNotice := recvEnv(t, other).GetErrorNotice(); errNotice == nil || errNotice.Code != "unauthorized" {
		t.Fatalf("expected unauthorized on spoofed sender, got %+v", errNotice)
	}

	sendEnv(t, other, &protocolv1.Envelope{
		ProtocolVersion: protocol.ProtocolVersionV1,
		MessageId:       "cand-nonpart",
		Payload: &protocolv1.Envelope_CandidateOffer{
			CandidateOffer: &protocolv1.CandidateOffer{
				SessionId:      "sess-cand",
				SenderDeviceId: "other-01",
			},
		},
	})
	if errNotice := recvEnv(t, other).GetErrorNotice(); errNotice == nil || errNotice.Code != "unauthorized" {
		t.Fatalf("expected unauthorized on non-participant, got %+v", errNotice)
	}
}

func TestCallRequestForwardsAccessPasswordProofVerbatim(t *testing.T) {
	ctx, cancel := context.WithCancel(context.Background())
	defer cancel()

	store := memory.NewStore()
	svc := application.NewSignalService(store, store, 30*time.Second)
	hub := NewHub(svc, "0.1.0-m1", nil)
	hub.StartSweeper(ctx, 30*time.Millisecond)

	srv := httptest.NewServer(hub)
	defer srv.Close()
	wsURL := "ws" + strings.TrimPrefix(srv.URL, "http")

	ctrl := registerClient(t, wsURL, "ctrl-pw-01", "android", false, 10)
	defer ctrl.Close()
	host := registerClient(t, wsURL, "host-pw-01", "linux", true, 20)
	defer host.Close()

	proof := make([]byte, 32)
	for i := range proof {
		proof[i] = byte(i + 1)
	}

	sendEnv(t, ctrl, &protocolv1.Envelope{
		ProtocolVersion: protocol.ProtocolVersionV1,
		MessageId:       "call-pw-01",
		TimestampMs:     time.Now().UnixMilli(),
		Payload: &protocolv1.Envelope_CallRequest{
			CallRequest: &protocolv1.CallRequest{
				SessionId:           "sess-pw-01",
				CallerDeviceId:      "ctrl-pw-01",
				CalleeDeviceId:      "host-pw-01",
				RequestedScope:      protocolv1.SessionScope_SESSION_SCOPE_CONTROL,
				ExpiresAtMs:         time.Now().Add(30 * time.Second).UnixMilli(),
				AccessPasswordProof: proof,
			},
		},
	})

	fwd := recvEnv(t, host).GetCallRequest()
	if fwd == nil {
		t.Fatalf("expected forwarded CallRequest on host")
	}
	if len(fwd.AccessPasswordProof) != len(proof) {
		t.Fatalf("expected proof length %d, got %d", len(proof), len(fwd.AccessPasswordProof))
	}
	for i := range proof {
		if fwd.AccessPasswordProof[i] != proof[i] {
			t.Fatalf("proof byte %d mismatch: got %d want %d", i, fwd.AccessPasswordProof[i], proof[i])
		}
	}
}
