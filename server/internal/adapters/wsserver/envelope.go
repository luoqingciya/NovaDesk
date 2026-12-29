package wsserver

import (
	"errors"
	"strconv"
	"time"

	"github.com/luoqingciya/NovaDesk/server/internal/domain"
	"github.com/luoqingciya/NovaDesk/server/internal/protocol"
	protocolv1 "github.com/luoqingciya/NovaDesk/server/internal/protocol/v1"
)

type isEnvelopePayload interface{}

func (h *Hub) newEnvelope(payload isEnvelopePayload) *protocolv1.Envelope {
	seq := h.msgSeq.Add(1)
	var idBuf [24]byte
	id := append(idBuf[:0], "srv-"...)
	id = strconv.AppendUint(id, seq, 10)
	env := &protocolv1.Envelope{
		ProtocolVersion: protocol.ProtocolVersionV1,
		MessageId:       string(id),
		TimestampMs:     time.Now().UnixMilli(),
	}
	switch p := payload.(type) {
	case *protocolv1.Envelope_DesktopQuery:
		env.Payload = p
	case *protocolv1.Envelope_DesktopReply:
		env.Payload = p
	case *protocolv1.Envelope_HelloAck:
		env.Payload = p
	case *protocolv1.Envelope_RegisterResponse:
		env.Payload = p
	case *protocolv1.Envelope_HeartbeatResponse:
		env.Payload = p
	case *protocolv1.Envelope_CallRequest:
		env.Payload = p
	case *protocolv1.Envelope_CallResponse:
		env.Payload = p
	case *protocolv1.Envelope_SessionEnd:
		env.Payload = p
	case *protocolv1.Envelope_ErrorNotice:
		env.Payload = p
	case *protocolv1.Envelope_RelayGrant:
		env.Payload = p
	case *protocolv1.Envelope_CandidateOffer:
		env.Payload = p
	}
	return env
}

func (h *Hub) registerFail(code string) *protocolv1.Envelope {
	return h.newEnvelope(&protocolv1.Envelope_RegisterResponse{
		RegisterResponse: &protocolv1.RegisterResponse{
			Accepted:  false,
			ErrorCode: code,
		},
	})
}

func (h *Hub) errorNotice(refMsgID, sessionID, code, detail string) *protocolv1.Envelope {
	return h.newEnvelope(&protocolv1.Envelope_ErrorNotice{
		ErrorNotice: &protocolv1.ErrorNotice{
			RefMessageId: refMsgID,
			SessionId:    sessionID,
			Code:         code,
			Detail:       detail,
		},
	})
}

func scopeFromPB(s protocolv1.SessionScope) (domain.SessionScope, error) {
	switch s {
	case protocolv1.SessionScope_SESSION_SCOPE_VIEW_ONLY:
		return domain.ScopeViewOnly, nil
	case protocolv1.SessionScope_SESSION_SCOPE_CONTROL:
		return domain.ScopeControl, nil
	default:
		return domain.ScopeUnspecified, errors.New("unspecified scope")
	}
}

func decisionFromPB(d protocolv1.CallDecision, g protocolv1.SessionScope) (domain.CallDecision, domain.SessionScope, error) {
	var dec domain.CallDecision
	switch d {
	case protocolv1.CallDecision_CALL_DECISION_ACCEPT_VIEW_ONLY:
		dec = domain.DecisionAcceptViewOnly
	case protocolv1.CallDecision_CALL_DECISION_ACCEPT_CONTROL:
		dec = domain.DecisionAcceptControl
	case protocolv1.CallDecision_CALL_DECISION_REJECT:
		dec = domain.DecisionReject
	default:
		return domain.DecisionUnspecified, domain.ScopeUnspecified, errors.New("unspecified decision")
	}
	var granted domain.SessionScope
	switch g {
	case protocolv1.SessionScope_SESSION_SCOPE_VIEW_ONLY:
		granted = domain.ScopeViewOnly
	case protocolv1.SessionScope_SESSION_SCOPE_CONTROL:
		granted = domain.ScopeControl
	case protocolv1.SessionScope_SESSION_SCOPE_UNSPECIFIED:
		granted = domain.ScopeUnspecified
	}
	return dec, granted, nil
}

func mapDomainErrorCode(err error) string {
	switch {
	case errors.Is(err, domain.ErrInvalidDeviceID):
		return "invalid_device_id"
	case errors.Is(err, domain.ErrInvalidSessionID):
		return "invalid_session_id"
	case errors.Is(err, domain.ErrDeviceOffline):
		return "device_offline"
	case errors.Is(err, domain.ErrHostingNotSupported):
		return "hosting_not_supported"
	case errors.Is(err, domain.ErrSelfCallNotAllowed):
		return "self_call_not_allowed"
	case errors.Is(err, domain.ErrSessionNotFound):
		return "session_not_found"
	case errors.Is(err, domain.ErrSessionExpired):
		return "session_expired"
	case errors.Is(err, domain.ErrScopeEscalation):
		return "scope_escalation_forbidden"
	case errors.Is(err, domain.ErrInvalidSignature):
		return "invalid_signature"
	case errors.Is(err, domain.ErrDeviceKeyMismatch):
		return "device_id_key_mismatch"
	case errors.Is(err, domain.ErrDuplicateMessage):
		return "duplicate_message"
	case errors.Is(err, domain.ErrDuplicateSession):
		return "duplicate_session"
	case errors.Is(err, domain.ErrUnauthorized):
		return "unauthorized"
	default:
		return "internal_error"
	}
}
