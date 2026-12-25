package protocol

import (
	"crypto/ed25519"
	"errors"
	"fmt"
	"net"
	"strings"

	"github.com/luoqingciya/NovaDesk/server/internal/domain"
	protocolv1 "github.com/luoqingciya/NovaDesk/server/internal/protocol/v1"
	"google.golang.org/protobuf/proto"
)

const (
	ProtocolVersionV1        uint32 = 1
	RegisterTranscriptPrefix        = "novadesk-register-v1:"
)

// PresenceProtocol requires explicit negotiation so old hubs cannot evict a desktop.
const PresenceProtocol = "novadesk.presence.v1"

func RegisterTranscript(deviceID, nonce string) []byte {
	return []byte(RegisterTranscriptPrefix + deviceID + ":" + nonce)
}

var (
	ErrUnsupportedVersion = errors.New("unsupported protocol version")
	ErrMissingPayload     = errors.New("missing envelope payload")
	ErrInvalidField       = errors.New("invalid protocol field")
)

func EncodeEnvelope(env *protocolv1.Envelope) ([]byte, error) {
	if err := ValidateEnvelope(env); err != nil {
		return nil, err
	}
	return proto.Marshal(env)
}

func DecodeAndValidateEnvelope(data []byte) (*protocolv1.Envelope, error) {
	var env protocolv1.Envelope
	if err := proto.Unmarshal(data, &env); err != nil {
		return nil, fmt.Errorf("protobuf decode: %w", err)
	}
	if err := ValidateEnvelope(&env); err != nil {
		return nil, err
	}
	return &env, nil
}

func validProbe(sid, probe string, key []byte) bool {
	return len(sid) > 0 && len(sid) <= 64 && len(probe) > 0 && len(probe) <= 64 && (len(key) == 0 || len(key) == ed25519.PublicKeySize)
}

func ValidateEnvelope(env *protocolv1.Envelope) error {
	if env == nil {
		return ErrMissingPayload
	}
	if env.ProtocolVersion != ProtocolVersionV1 {
		return fmt.Errorf("%w: %d", ErrUnsupportedVersion, env.ProtocolVersion)
	}
	if strings.TrimSpace(env.MessageId) == "" || len(env.MessageId) > 128 {
		return fmt.Errorf("%w: message_id must be 1..128 bytes", ErrInvalidField)
	}
	if env.Payload == nil {
		return ErrMissingPayload
	}

	switch p := env.Payload.(type) {
	case *protocolv1.Envelope_Hello:
		if p.Hello.MinProtocolVersion == 0 || p.Hello.MaxProtocolVersion < p.Hello.MinProtocolVersion {
			return fmt.Errorf("%w: hello protocol version range", ErrInvalidField)
		}
	case *protocolv1.Envelope_HelloAck:
		if p.HelloAck.Accepted && p.HelloAck.SelectedProtocolVersion != ProtocolVersionV1 {
			return fmt.Errorf("%w: %d", ErrUnsupportedVersion, p.HelloAck.SelectedProtocolVersion)
		}
	case *protocolv1.Envelope_RegisterRequest:
		req := p.RegisterRequest
		if strings.TrimSpace(req.DeviceId) == "" {
			return fmt.Errorf("%w: register_request.device_id", ErrInvalidField)
		}
		if len(req.PublicKey) != ed25519.PublicKeySize {
			return fmt.Errorf("%w: register_request.public_key must be 32 bytes", ErrInvalidField)
		}
		if len(req.ProofSignature) != 0 && len(req.ProofSignature) != ed25519.SignatureSize {
			return fmt.Errorf("%w: register_request.proof_signature must be 64 bytes", ErrInvalidField)
		}
		if req.Capabilities == nil {
			return fmt.Errorf("%w: register_request.capabilities", ErrInvalidField)
		}
	case *protocolv1.Envelope_RegisterResponse:
	case *protocolv1.Envelope_HeartbeatRequest:
		if strings.TrimSpace(p.HeartbeatRequest.DeviceId) == "" {
			return fmt.Errorf("%w: heartbeat_request.device_id", ErrInvalidField)
		}
	case *protocolv1.Envelope_DesktopQuery:
		q := p.DesktopQuery
		if !validProbe(q.SessionId, q.ProbeId, q.PeerPublicKey) {
			return ErrInvalidField
		}
	case *protocolv1.Envelope_DesktopReply:
		r := p.DesktopReply
		if !validProbe(r.SessionId, r.ProbeId, r.PeerPublicKey) {
			return ErrInvalidField
		}
		switch r.State {
		case "ready", "locked", "manual", "busy", "waiting", "offline", "expired":
		default:
			return ErrInvalidField
		}
	case *protocolv1.Envelope_HeartbeatResponse:
	case *protocolv1.Envelope_CallRequest:
		call := p.CallRequest
		if strings.TrimSpace(call.SessionId) == "" || strings.TrimSpace(call.CallerDeviceId) == "" || strings.TrimSpace(call.CalleeDeviceId) == "" {
			return fmt.Errorf("%w: call_request ids must not be empty", ErrInvalidField)
		}
		if call.RequestedScope == protocolv1.SessionScope_SESSION_SCOPE_UNSPECIFIED {
			return fmt.Errorf("%w: call_request.requested_scope", ErrInvalidField)
		}
	case *protocolv1.Envelope_CallResponse:
		resp := p.CallResponse
		if strings.TrimSpace(resp.SessionId) == "" {
			return fmt.Errorf("%w: call_response.session_id", ErrInvalidField)
		}
		switch resp.Decision {
		case protocolv1.CallDecision_CALL_DECISION_UNSPECIFIED:
			return fmt.Errorf("%w: call_response.decision", ErrInvalidField)
		case protocolv1.CallDecision_CALL_DECISION_REJECT:
			if resp.GrantedScope != protocolv1.SessionScope_SESSION_SCOPE_UNSPECIFIED {
				return fmt.Errorf("%w: rejected call must not grant scope", ErrInvalidField)
			}
		case protocolv1.CallDecision_CALL_DECISION_ACCEPT_VIEW_ONLY:
			if resp.GrantedScope == protocolv1.SessionScope_SESSION_SCOPE_CONTROL {
				return fmt.Errorf("%w: cannot grant control on accept_view_only", ErrInvalidField)
			}
			if resp.GrantedScope == protocolv1.SessionScope_SESSION_SCOPE_UNSPECIFIED {
				return fmt.Errorf("%w: accepted call must specify granted_scope", ErrInvalidField)
			}
		case protocolv1.CallDecision_CALL_DECISION_ACCEPT_CONTROL:
			if resp.GrantedScope != protocolv1.SessionScope_SESSION_SCOPE_CONTROL {
				return fmt.Errorf("%w: accept_control must grant control scope", ErrInvalidField)
			}
		default:
			return fmt.Errorf("%w: unknown decision", ErrInvalidField)
		}
	case *protocolv1.Envelope_SessionEnd:
		end := p.SessionEnd
		if strings.TrimSpace(end.SessionId) == "" {
			return fmt.Errorf("%w: session_end.session_id", ErrInvalidField)
		}
		if end.Reason == protocolv1.EndReason_END_REASON_UNSPECIFIED {
			return fmt.Errorf("%w: session_end.reason", ErrInvalidField)
		}
	case *protocolv1.Envelope_ErrorNotice:
		errNotice := p.ErrorNotice
		if strings.TrimSpace(errNotice.Code) == "" {
			return fmt.Errorf("%w: error_notice.code", ErrInvalidField)
		}
	case *protocolv1.Envelope_RelayGrant:
		grant := p.RelayGrant
		if strings.TrimSpace(grant.SessionId) == "" || strings.TrimSpace(grant.RelayUrl) == "" || strings.TrimSpace(grant.Voucher) == "" {
			return fmt.Errorf("%w: relay_grant fields must not be empty", ErrInvalidField)
		}
		if grant.Role != "controller" && grant.Role != "host" {
			return fmt.Errorf("%w: relay_grant.role", ErrInvalidField)
		}
	case *protocolv1.Envelope_RelayAuthRequest:
		req := p.RelayAuthRequest
		if strings.TrimSpace(req.SessionId) == "" || strings.TrimSpace(req.DeviceId) == "" || strings.TrimSpace(req.Voucher) == "" {
			return fmt.Errorf("%w: relay_auth_request fields must not be empty", ErrInvalidField)
		}
		if req.Role != "controller" && req.Role != "host" {
			return fmt.Errorf("%w: relay_auth_request.role", ErrInvalidField)
		}
	case *protocolv1.Envelope_RelayAuthResponse:
	case *protocolv1.Envelope_CandidateOffer:
		offer := p.CandidateOffer
		if strings.TrimSpace(offer.SessionId) == "" || strings.TrimSpace(offer.SenderDeviceId) == "" {
			return fmt.Errorf("%w: candidate_offer session_id and sender_device_id must not be empty", ErrInvalidField)
		}
		if len(offer.Candidates) > 16 {
			return fmt.Errorf("%w: candidate_offer.candidates max 16", ErrInvalidField)
		}
		for _, c := range offer.Candidates {
			if net.ParseIP(c.Ip) == nil {
				return fmt.Errorf("%w: candidate_offer.candidates.ip", ErrInvalidField)
			}
			if c.Port < 1 || c.Port > 65535 {
				return fmt.Errorf("%w: candidate_offer.candidates.port", ErrInvalidField)
			}
			if c.Transport != "tcp" && c.Transport != "udp" {
				return fmt.Errorf("%w: candidate_offer.candidates.transport", ErrInvalidField)
			}
			if c.Kind != protocolv1.CandidateKind_CANDIDATE_KIND_HOST && c.Kind != protocolv1.CandidateKind_CANDIDATE_KIND_REFLEXIVE {
				return fmt.Errorf("%w: candidate_offer.candidates.kind", ErrInvalidField)
			}
		}
	default:
		return ErrMissingPayload
	}
	return nil
}

func CapabilitiesFromPB(caps *protocolv1.DeviceCapabilities) (domain.DeviceCapabilities, error) {
	if caps == nil {
		return domain.DeviceCapabilities{}, fmt.Errorf("%w: capabilities", ErrInvalidField)
	}
	switch caps.Platform {
	case "linux", "windows":
	case "android":
		if caps.CanHost {
			return domain.DeviceCapabilities{}, fmt.Errorf("%w: android cannot host", ErrInvalidField)
		}
	default:
		return domain.DeviceCapabilities{}, fmt.Errorf("%w: unknown platform %q", ErrInvalidField, caps.Platform)
	}
	return domain.DeviceCapabilities{
		CanControl: caps.CanControl,
		CanHost:    caps.CanHost,
		Platform:   caps.Platform,
	}, nil
}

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
