package protocol

import (
	"crypto/ed25519"
	"errors"
	"fmt"
	"net/netip"
	"strings"

	"github.com/luoqingciya/NovaDesk/server/internal/domain"
	protocolv1 "github.com/luoqingciya/NovaDesk/server/internal/protocol/v1"
	"google.golang.org/protobuf/proto"
)

const (
	ProtocolVersionV1        uint32 = 1
	RegisterTranscriptPrefix        = domain.RegisterTranscriptPrefix
)

// PresenceProtocol requires explicit negotiation so old hubs cannot evict a desktop.
const PresenceProtocol = "novadesk.presence.v1"

func RegisterTranscript(deviceID, nonce string) []byte {
	return domain.RegisterTranscript(deviceID, nonce)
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

// AppendEncodedEnvelope validates env and appends its protobuf wire encoding onto dst.
func AppendEncodedEnvelope(dst []byte, env *protocolv1.Envelope) ([]byte, error) {
	if err := ValidateEnvelope(env); err != nil {
		return nil, err
	}
	return proto.MarshalOptions{}.MarshalAppend(dst, env)
}

// AppendTrustedEnvelope appends the protobuf wire encoding of a server-constructed
// envelope onto dst without running full ingress validation.
func AppendTrustedEnvelope(dst []byte, env *protocolv1.Envelope) ([]byte, error) {
	if env == nil || env.Payload == nil {
		return nil, ErrMissingPayload
	}
	return proto.MarshalOptions{}.MarshalAppend(dst, env)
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
		if p.Hello == nil {
			return ErrMissingPayload
		}
		if p.Hello.MinProtocolVersion == 0 || p.Hello.MaxProtocolVersion < p.Hello.MinProtocolVersion {
			return fmt.Errorf("%w: hello protocol version range", ErrInvalidField)
		}
	case *protocolv1.Envelope_HelloAck:
		if p.HelloAck == nil {
			return ErrMissingPayload
		}
		if p.HelloAck.Accepted && p.HelloAck.SelectedProtocolVersion != ProtocolVersionV1 {
			return fmt.Errorf("%w: %d", ErrUnsupportedVersion, p.HelloAck.SelectedProtocolVersion)
		}
	case *protocolv1.Envelope_RegisterRequest:
		req := p.RegisterRequest
		if req == nil {
			return ErrMissingPayload
		}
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
		if p.RegisterResponse == nil {
			return ErrMissingPayload
		}
	case *protocolv1.Envelope_HeartbeatRequest:
		if p.HeartbeatRequest == nil {
			return ErrMissingPayload
		}
		if strings.TrimSpace(p.HeartbeatRequest.DeviceId) == "" {
			return fmt.Errorf("%w: heartbeat_request.device_id", ErrInvalidField)
		}
	case *protocolv1.Envelope_DesktopQuery:
		q := p.DesktopQuery
		if q == nil {
			return ErrMissingPayload
		}
		if !validProbe(q.SessionId, q.ProbeId, q.PeerPublicKey) {
			return ErrInvalidField
		}
	case *protocolv1.Envelope_DesktopReply:
		r := p.DesktopReply
		if r == nil {
			return ErrMissingPayload
		}
		if !validProbe(r.SessionId, r.ProbeId, r.PeerPublicKey) {
			return ErrInvalidField
		}
		switch r.State {
		case "ready", "locked", "manual", "busy", "waiting", "offline", "expired":
		default:
			return ErrInvalidField
		}
	case *protocolv1.Envelope_HeartbeatResponse:
		if p.HeartbeatResponse == nil {
			return ErrMissingPayload
		}
	case *protocolv1.Envelope_CallRequest:
		call := p.CallRequest
		if call == nil {
			return ErrMissingPayload
		}
		if strings.TrimSpace(call.SessionId) == "" || strings.TrimSpace(call.CallerDeviceId) == "" || strings.TrimSpace(call.CalleeDeviceId) == "" {
			return fmt.Errorf("%w: call_request ids must not be empty", ErrInvalidField)
		}
		if call.RequestedScope == protocolv1.SessionScope_SESSION_SCOPE_UNSPECIFIED {
			return fmt.Errorf("%w: call_request.requested_scope", ErrInvalidField)
		}
	case *protocolv1.Envelope_CallResponse:
		resp := p.CallResponse
		if resp == nil {
			return ErrMissingPayload
		}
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
		if end == nil {
			return ErrMissingPayload
		}
		if strings.TrimSpace(end.SessionId) == "" {
			return fmt.Errorf("%w: session_end.session_id", ErrInvalidField)
		}
		if end.Reason == protocolv1.EndReason_END_REASON_UNSPECIFIED {
			return fmt.Errorf("%w: session_end.reason", ErrInvalidField)
		}
	case *protocolv1.Envelope_ErrorNotice:
		errNotice := p.ErrorNotice
		if errNotice == nil {
			return ErrMissingPayload
		}
		if strings.TrimSpace(errNotice.Code) == "" {
			return fmt.Errorf("%w: error_notice.code", ErrInvalidField)
		}
	case *protocolv1.Envelope_RelayGrant:
		grant := p.RelayGrant
		if grant == nil {
			return ErrMissingPayload
		}
		if strings.TrimSpace(grant.SessionId) == "" || strings.TrimSpace(grant.RelayUrl) == "" || strings.TrimSpace(grant.Voucher) == "" {
			return fmt.Errorf("%w: relay_grant fields must not be empty", ErrInvalidField)
		}
		if grant.Role != "controller" && grant.Role != "host" {
			return fmt.Errorf("%w: relay_grant.role", ErrInvalidField)
		}
	case *protocolv1.Envelope_RelayAuthRequest:
		req := p.RelayAuthRequest
		if req == nil {
			return ErrMissingPayload
		}
		if strings.TrimSpace(req.SessionId) == "" || strings.TrimSpace(req.DeviceId) == "" || strings.TrimSpace(req.Voucher) == "" {
			return fmt.Errorf("%w: relay_auth_request fields must not be empty", ErrInvalidField)
		}
		if req.Role != "controller" && req.Role != "host" {
			return fmt.Errorf("%w: relay_auth_request.role", ErrInvalidField)
		}
	case *protocolv1.Envelope_RelayAuthResponse:
		if p.RelayAuthResponse == nil {
			return ErrMissingPayload
		}
	case *protocolv1.Envelope_CandidateOffer:
		offer := p.CandidateOffer
		if offer == nil {
			return ErrMissingPayload
		}
		if strings.TrimSpace(offer.SessionId) == "" || strings.TrimSpace(offer.SenderDeviceId) == "" {
			return fmt.Errorf("%w: candidate_offer session_id and sender_device_id must not be empty", ErrInvalidField)
		}
		if len(offer.Candidates) > 16 {
			return fmt.Errorf("%w: candidate_offer.candidates max 16", ErrInvalidField)
		}
		for _, c := range offer.Candidates {
			if c == nil {
				return fmt.Errorf("%w: candidate_offer.candidates entry is nil", ErrInvalidField)
			}
			addr, err := netip.ParseAddr(c.Ip)
			if err != nil || addr.Zone() != "" {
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
