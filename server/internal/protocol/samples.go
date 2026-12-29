package protocol

import (
	"crypto/ed25519"

	protocolv1 "github.com/luoqingciya/NovaDesk/server/internal/protocol/v1"
)

func CanonicalValidSamples() map[string]*protocolv1.Envelope {
	seed := make([]byte, ed25519.SeedSize)
	for i := range seed {
		seed[i] = byte(i + 1)
	}
	privKey := ed25519.NewKeyFromSeed(seed)
	pubKey := privKey.Public().(ed25519.PublicKey)
	sig := ed25519.Sign(privKey, RegisterTranscript("linux-host-01", "nonce-abc"))

	return map[string]*protocolv1.Envelope{
		"hello_v1": {
			ProtocolVersion: ProtocolVersionV1,
			MessageId:       "msg-hello-1",
			TimestampMs:     1765800000000,
			Payload: &protocolv1.Envelope_Hello{
				Hello: &protocolv1.Hello{
					MinProtocolVersion: 1,
					MaxProtocolVersion: 1,
					ClientVersion:      "0.1.0-m0",
				},
			},
		},
		"hello_ack_v1": {
			ProtocolVersion: ProtocolVersionV1,
			MessageId:       "msg-hello-ack-1",
			TimestampMs:     1765800000010,
			Payload: &protocolv1.Envelope_HelloAck{
				HelloAck: &protocolv1.HelloAck{
					SelectedProtocolVersion: 1,
					Accepted:                true,
					ServerVersion:           "0.1.0-m0",
					ChallengeNonce:          "nonce-abc",
				},
			},
		},
		"register_request_linux": {
			ProtocolVersion: ProtocolVersionV1,
			MessageId:       "msg-reg-1",
			TimestampMs:     1765800000100,
			Payload: &protocolv1.Envelope_RegisterRequest{
				RegisterRequest: &protocolv1.RegisterRequest{
					DeviceId:  "linux-host-01",
					PublicKey: append([]byte(nil), pubKey...),
					Capabilities: &protocolv1.DeviceCapabilities{
						CanControl: true,
						CanHost:    true,
						Platform:   "linux",
					},
					Nonce:          "nonce-abc",
					ProofSignature: sig,
				},
			},
		},
		"register_response_ok": {
			ProtocolVersion: ProtocolVersionV1,
			MessageId:       "msg-reg-resp-1",
			TimestampMs:     1765800000120,
			Payload: &protocolv1.Envelope_RegisterResponse{
				RegisterResponse: &protocolv1.RegisterResponse{
					Accepted:        true,
					LeaseTtlSeconds: 60,
				},
			},
		},
		"heartbeat_request": {
			ProtocolVersion: ProtocolVersionV1,
			MessageId:       "msg-hb-1",
			TimestampMs:     1765800005000,
			Payload: &protocolv1.Envelope_HeartbeatRequest{
				HeartbeatRequest: &protocolv1.HeartbeatRequest{
					DeviceId: "linux-host-01",
				},
			},
		},
		"heartbeat_response": {
			ProtocolVersion: ProtocolVersionV1,
			MessageId:       "msg-hb-resp-1",
			TimestampMs:     1765800005010,
			Payload: &protocolv1.Envelope_HeartbeatResponse{
				HeartbeatResponse: &protocolv1.HeartbeatResponse{
					LeaseTtlSeconds: 60,
					ServerTimeMs:    1765800005010,
				},
			},
		},
		"call_request_control": {
			ProtocolVersion: ProtocolVersionV1,
			MessageId:       "msg-call-1",
			TimestampMs:     1765800010000,
			Payload: &protocolv1.Envelope_CallRequest{
				CallRequest: &protocolv1.CallRequest{
					SessionId:       "sess-m0-001",
					CallerDeviceId:  "android-ctrl-01",
					CalleeDeviceId:  "linux-host-01",
					RequestedScope:  protocolv1.SessionScope_SESSION_SCOPE_CONTROL,
					ExpiresAtMs:     1765800040000,
					CallerPublicKey: append([]byte(nil), pubKey...),
				},
			},
		},
		"call_response_accept_view": {
			ProtocolVersion: ProtocolVersionV1,
			MessageId:       "msg-call-resp-1",
			TimestampMs:     1765800012000,
			Payload: &protocolv1.Envelope_CallResponse{
				CallResponse: &protocolv1.CallResponse{
					SessionId:    "sess-m0-001",
					Decision:     protocolv1.CallDecision_CALL_DECISION_ACCEPT_VIEW_ONLY,
					GrantedScope: protocolv1.SessionScope_SESSION_SCOPE_VIEW_ONLY,
					Reason:       "host downgraded to view-only",
				},
			},
		},
		"session_end_revoked": {
			ProtocolVersion: ProtocolVersionV1,
			MessageId:       "msg-end-1",
			TimestampMs:     1765800050000,
			Payload: &protocolv1.Envelope_SessionEnd{
				SessionEnd: &protocolv1.SessionEnd{
					SessionId: "sess-m0-001",
					Reason:    protocolv1.EndReason_END_REASON_REVOKED,
					Detail:    "user revoked session",
				},
			},
		},
		"error_notice_offline": {
			ProtocolVersion: ProtocolVersionV1,
			MessageId:       "msg-err-1",
			TimestampMs:     1765800060000,
			Payload: &protocolv1.Envelope_ErrorNotice{
				ErrorNotice: &protocolv1.ErrorNotice{
					RefMessageId: "msg-call-2",
					SessionId:    "sess-m1-002",
					Code:         "device_offline",
					Detail:       "target device is offline",
				},
			},
		},
		"relay_grant_host": {
			ProtocolVersion: ProtocolVersionV1,
			MessageId:       "msg-grant-1",
			TimestampMs:     1765800070000,
			Payload: &protocolv1.Envelope_RelayGrant{
				RelayGrant: &protocolv1.RelayGrant{
					SessionId:   "sess-m2-001",
					RelayUrl:    "ws://127.0.0.1:18082/ws/relay/v1",
					Voucher:     "sample-signed-voucher",
					ExpiresAtMs: 1765800100000,
					Role:        "host",
				},
			},
		},
		"relay_auth_request_host": {
			ProtocolVersion: ProtocolVersionV1,
			MessageId:       "msg-rauth-1",
			TimestampMs:     1765800071000,
			Payload: &protocolv1.Envelope_RelayAuthRequest{
				RelayAuthRequest: &protocolv1.RelayAuthRequest{
					SessionId: "sess-m2-001",
					DeviceId:  "linux-host-01",
					Role:      "host",
					Voucher:   "sample-signed-voucher",
				},
			},
		},
		"relay_auth_response_paired": {
			ProtocolVersion: ProtocolVersionV1,
			MessageId:       "msg-rauth-resp-1",
			TimestampMs:     1765800072000,
			Payload: &protocolv1.Envelope_RelayAuthResponse{
				RelayAuthResponse: &protocolv1.RelayAuthResponse{
					Accepted: true,
					Paired:   true,
					Detail:   "paired",
				},
			},
		},
		"candidate_offer_host": {
			ProtocolVersion: ProtocolVersionV1,
			MessageId:       "msg-cand-1",
			TimestampMs:     1765800073000,
			Payload: &protocolv1.Envelope_CandidateOffer{
				CandidateOffer: &protocolv1.CandidateOffer{
					SessionId:      "sess-m4-001",
					SenderDeviceId: "linux-host-01",
					Candidates: []*protocolv1.DirectCandidate{
						{
							Ip:        "192.168.1.42",
							Port:      45123,
							Transport: "tcp",
							Kind:      protocolv1.CandidateKind_CANDIDATE_KIND_HOST,
							Priority:  100,
						},
					},
					DirectTimeoutMs: 2000,
				},
			},
		},
	}
}
