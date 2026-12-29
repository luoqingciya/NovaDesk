package wsserver

import (
	"context"
	"crypto/ed25519"
	"errors"
	"time"

	"github.com/luoqingciya/NovaDesk/server/internal/domain"
	protocolv1 "github.com/luoqingciya/NovaDesk/server/internal/protocol/v1"
)

type voucherIssuer struct {
	priv       ed25519.PrivateKey
	relayURL   string
	voucherTTL time.Duration
}

func (h *Hub) handleCallRequest(
	ctx context.Context,
	conn *clientConn,
	deviceID string,
	msgID string,
	call *protocolv1.CallRequest,
) bool {
	switch h.requireRegisteredAndDedup(ctx, conn, deviceID, msgID, call.SessionId) {
	case authEvictedReturn:
		return false
	case authRejectedContinue:
		return true
	}
	if call.CallerDeviceId != deviceID {
		_ = conn.sendEnvelope(h.errorNotice(msgID, call.SessionId, "unauthorized", "caller_device_id does not match connection"))
		return true
	}
	scope, scopeErr := scopeFromPB(call.RequestedScope)
	if scopeErr != nil {
		_ = conn.sendEnvelope(h.errorNotice(msgID, call.SessionId, "invalid_scope", scopeErr.Error()))
		return true
	}
	ttl := 30 * time.Second
	if call.ExpiresAtMs > 0 {
		delta := time.Until(time.UnixMilli(call.ExpiresAtMs))
		if delta <= 0 {
			_ = conn.sendEnvelope(h.errorNotice(msgID, call.SessionId, "session_expired", "call expires_at_ms already elapsed"))
			return true
		}
		if delta > maxCallTTL {
			delta = maxCallTTL
		}
		ttl = delta
	}
	rec, callerPubKey, callErr := h.svc.ForwardCallWithCallerKey(ctx, call.SessionId, call.CallerDeviceId, call.CalleeDeviceId, scope, ttl)
	if callErr != nil {
		if errors.Is(callErr, domain.ErrDeviceOffline) {
			conn.desktop.allow(call.SessionId, call.CalleeDeviceId)
		}
		_ = conn.sendEnvelope(h.errorNotice(msgID, call.SessionId, mapDomainErrorCode(callErr), callErr.Error()))
		return true
	}
	// Never send access proofs or a relay grant to a presence-only agent.
	target := h.connection(rec.CalleeID)
	if target != nil && target.presence {
		if _, err := h.svc.RespondCall(ctx, rec.SessionID, rec.CalleeID, domain.DecisionReject, domain.ScopeUnspecified); err != nil {
			_ = conn.sendEnvelope(h.errorNotice(msgID, rec.SessionID, mapDomainErrorCode(err), err.Error()))
			return true
		}
		conn.desktop.allow(rec.SessionID, rec.CalleeID)
		_ = conn.sendEnvelope(h.newEnvelope(&protocolv1.Envelope_CallResponse{
			CallResponse: &protocolv1.CallResponse{
				SessionId: rec.SessionID,
				Decision:  protocolv1.CallDecision_CALL_DECISION_REJECT,
				Reason:    "desktop_not_ready",
			},
		}))
		return true
	}
	forwarded := h.newEnvelope(&protocolv1.Envelope_CallRequest{
		CallRequest: &protocolv1.CallRequest{
			SessionId:           rec.SessionID,
			CallerDeviceId:      rec.CallerID,
			CalleeDeviceId:      rec.CalleeID,
			RequestedScope:      call.RequestedScope,
			ExpiresAtMs:         rec.ExpiresAt.UnixMilli(),
			CallerPublicKey:     callerPubKey,
			AccessPasswordProof: call.AccessPasswordProof,
		},
	})
	if target == nil || target.sendEnvelope(forwarded) != nil {
		conn.desktop.allow(rec.SessionID, rec.CalleeID)
		_, _ = h.svc.EndSession(ctx, rec.SessionID, "")
		_ = conn.sendEnvelope(h.errorNotice(msgID, rec.SessionID, "device_offline", "callee connection unavailable"))
	}
	return true
}

func (h *Hub) handleCallResponse(
	ctx context.Context,
	conn *clientConn,
	deviceID string,
	msgID string,
	resp *protocolv1.CallResponse,
) bool {
	switch h.requireRegisteredAndDedup(ctx, conn, deviceID, msgID, resp.SessionId) {
	case authEvictedReturn:
		return false
	case authRejectedContinue:
		return true
	}
	decision, granted, decErr := decisionFromPB(resp.Decision, resp.GrantedScope)
	if decErr != nil {
		_ = conn.sendEnvelope(h.errorNotice(msgID, resp.SessionId, "invalid_decision", decErr.Error()))
		return true
	}
	rec, respErr := h.svc.RespondCall(ctx, resp.SessionId, deviceID, decision, granted)
	if respErr != nil {
		_ = conn.sendEnvelope(h.errorNotice(msgID, resp.SessionId, mapDomainErrorCode(respErr), respErr.Error()))
		return true
	}
	if decision == domain.DecisionReject && (resp.Reason == "desktop_unavailable" || resp.Reason == "device_busy_or_controller_only") {
		h.allowDesktopWait(rec)
	}
	var calleePubKey []byte
	if calleeLease, ok, leaseErr := h.svc.GetLease(ctx, rec.CalleeID); leaseErr == nil && ok {
		calleePubKey = calleeLease.PublicKey
	}
	forwarded := h.newEnvelope(&protocolv1.Envelope_CallResponse{
		CallResponse: &protocolv1.CallResponse{
			SessionId:       rec.SessionID,
			Decision:        resp.Decision,
			GrantedScope:    resp.GrantedScope,
			Reason:          resp.Reason,
			CalleePublicKey: calleePubKey,
		},
	})
	if !h.sendToDevice(rec.CallerID, forwarded) {
		if rec.Status == domain.StatusActive {
			_, _ = h.svc.EndSession(ctx, rec.SessionID, "")
		}
		_ = conn.sendEnvelope(h.errorNotice(msgID, rec.SessionID, "device_offline", "caller disconnected"))
		return true
	}
	if h.issuer != nil && rec.Status == domain.StatusActive {
		h.issueRelayGrants(rec)
	}
	return true
}

func (h *Hub) handleSessionEnd(
	ctx context.Context,
	conn *clientConn,
	deviceID string,
	msgID string,
	end *protocolv1.SessionEnd,
) bool {
	switch h.requireRegisteredAndDedup(ctx, conn, deviceID, msgID, end.SessionId) {
	case authEvictedReturn:
		return false
	case authRejectedContinue:
		return true
	}
	rec, alreadyEnded, endErr := h.svc.EndSessionOnce(ctx, end.SessionId, deviceID)
	if endErr != nil {
		_ = conn.sendEnvelope(h.errorNotice(msgID, end.SessionId, mapDomainErrorCode(endErr), endErr.Error()))
		return true
	}
	if alreadyEnded {
		return true
	}
	if deviceID == rec.CalleeID && (end.Detail == "desktop_unavailable" || end.Reason == protocolv1.EndReason_END_REASON_TIMEOUT) {
		h.allowDesktopWait(rec)
	}
	peerID := rec.CallerID
	if peerID == deviceID {
		peerID = rec.CalleeID
	}
	h.sendToDevice(peerID, h.newEnvelope(&protocolv1.Envelope_SessionEnd{
		SessionEnd: &protocolv1.SessionEnd{
			SessionId: rec.SessionID,
			Reason:    end.Reason,
			Detail:    end.Detail,
		},
	}))
	return true
}

func (h *Hub) handleCandidateOffer(
	ctx context.Context,
	conn *clientConn,
	deviceID string,
	msgID string,
	offer *protocolv1.CandidateOffer,
) bool {
	switch h.requireRegisteredAndDedup(ctx, conn, deviceID, msgID, offer.SessionId) {
	case authEvictedReturn:
		return false
	case authRejectedContinue:
		return true
	}
	if offer.SenderDeviceId != deviceID {
		_ = conn.sendEnvelope(h.errorNotice(msgID, offer.SessionId, "unauthorized", "sender_device_id does not match connection"))
		return true
	}
	rec, ok, sessErr := h.svc.GetSession(ctx, offer.SessionId)
	if sessErr != nil {
		_ = conn.sendEnvelope(h.errorNotice(msgID, offer.SessionId, "internal_error", sessErr.Error()))
		return true
	}
	if !ok {
		_ = conn.sendEnvelope(h.errorNotice(msgID, offer.SessionId, "session_not_found", "session does not exist"))
		return true
	}
	if rec.Status != domain.StatusActive {
		_ = conn.sendEnvelope(h.errorNotice(msgID, offer.SessionId, "session_not_active", "candidate offer requires an active session"))
		return true
	}
	if deviceID != rec.CallerID && deviceID != rec.CalleeID {
		_ = conn.sendEnvelope(h.errorNotice(msgID, offer.SessionId, "unauthorized", "device is not a participant in session"))
		return true
	}
	peerID := rec.CallerID
	if peerID == deviceID {
		peerID = rec.CalleeID
	}
	forwarded := h.newEnvelope(&protocolv1.Envelope_CandidateOffer{
		CandidateOffer: &protocolv1.CandidateOffer{
			SessionId:       rec.SessionID,
			SenderDeviceId:  offer.SenderDeviceId,
			Candidates:      offer.Candidates,
			DirectTimeoutMs: offer.DirectTimeoutMs,
		},
	})
	if !h.sendToDevice(peerID, forwarded) {
		_ = conn.sendEnvelope(h.errorNotice(msgID, rec.SessionID, "device_offline", "peer connection unavailable"))
	}
	return true
}

func (h *Hub) issueRelayGrants(rec domain.SessionRecord) {
	if h.issuer == nil {
		return
	}
	expiresAtMs := h.svc.Now().Add(h.issuer.voucherTTL).UnixMilli()
	mint := func(deviceID string, role domain.RelayRole) (*protocolv1.Envelope, error) {
		tid, err := domain.NewTokenID()
		if err != nil {
			return nil, err
		}
		token, err := domain.SignRelayVoucher(h.issuer.priv, domain.VoucherClaims{
			TokenID:     tid,
			SessionID:   rec.SessionID,
			DeviceID:    deviceID,
			Role:        role,
			ExpiresAtMs: expiresAtMs,
		})
		if err != nil {
			return nil, err
		}
		return h.newEnvelope(&protocolv1.Envelope_RelayGrant{
			RelayGrant: &protocolv1.RelayGrant{
				SessionId:   rec.SessionID,
				RelayUrl:    h.issuer.relayURL,
				Voucher:     token,
				ExpiresAtMs: expiresAtMs,
				Role:        string(role),
			},
		}), nil
	}

	if ctrlGrant, err := mint(rec.CallerID, domain.RoleController); err == nil {
		h.sendToDevice(rec.CallerID, ctrlGrant)
	}
	if hostGrant, err := mint(rec.CalleeID, domain.RoleHost); err == nil {
		h.sendToDevice(rec.CalleeID, hostGrant)
	}
}
