package wsserver

import (
	"context"
	"errors"
	"time"

	"github.com/gorilla/websocket"
	"github.com/luoqingciya/NovaDesk/server/internal/protocol"
	protocolv1 "github.com/luoqingciya/NovaDesk/server/internal/protocol/v1"
)

type connSessionState struct {
	helloDone bool
	nonce     string
	deviceID  string
}

func (h *Hub) handleConnection(ctx context.Context, conn *clientConn) {
	var state connSessionState

	defer func() {
		_ = conn.ws.Close()
		if state.deviceID == "" {
			return
		}
		devLock := h.deviceLock(state.deviceID)
		devLock.Lock()
		removed := h.removeConnIfMatch(state.deviceID, conn)
		if !removed {
			devLock.Unlock()
			return
		}
		ended, err := h.svc.Unregister(context.Background(), state.deviceID)
		devLock.Unlock()
		if err != nil {
			h.logger.Warn("unregister on disconnect failed", "device_id", state.deviceID, "error", err)
			return
		}
		for _, rec := range ended {
			if state.deviceID == rec.CalleeID {
				h.allowDesktopWait(rec)
			}
			peerID := rec.CallerID
			if peerID == state.deviceID {
				peerID = rec.CalleeID
			}
			endEnv := h.newEnvelope(&protocolv1.Envelope_SessionEnd{
				SessionEnd: &protocolv1.SessionEnd{
					SessionId: rec.SessionID,
					Reason:    protocolv1.EndReason_END_REASON_PEER_OFFLINE,
					Detail:    "peer disconnected",
				},
			})
			raw, encErr := protocol.AppendTrustedEnvelope(nil, endEnv)
			if encErr == nil {
				h.sendRawAsync(peerID, raw, writeTimeout)
			}
		}
	}()

	pongWait := max(h.svc.LeaseTTL()*2, 45*time.Second)
	pingInterval := max(h.svc.LeaseTTL()/2, 15*time.Second)
	readRefreshStep := min(pongWait/4, 5*time.Second)
	var lastReadRefresh time.Time

	// Enforce a strict pre-registration deadline so unauthenticated slowloris sockets cannot occupy slots.
	_ = conn.ws.SetReadDeadline(time.Now().Add(preRegisterTimeout))
	conn.ws.SetPongHandler(func(string) error {
		if state.deviceID != "" {
			now := time.Now()
			lastReadRefresh = now
			return conn.ws.SetReadDeadline(now.Add(pongWait))
		}
		return nil
	})
	done := make(chan struct{})
	defer close(done)
	go func() {
		ticker := time.NewTicker(pingInterval)
		defer ticker.Stop()
		for {
			select {
			case <-done:
				return
			case <-ticker.C:
				if err := conn.sendPing(); err != nil {
					_ = conn.ws.Close()
					return
				}
			}
		}
	}()

	for {
		msgType, raw, release, err := readWSFrame(conn.ws)
		if err != nil {
			return
		}
		if state.deviceID != "" {
			now := time.Now()
			if lastReadRefresh.IsZero() || now.Sub(lastReadRefresh) >= readRefreshStep {
				lastReadRefresh = now
				_ = conn.ws.SetReadDeadline(now.Add(pongWait))
			}
		}
		if msgType != websocket.BinaryMessage {
			release()
			_ = conn.sendEnvelope(h.errorNotice("", "", "unsupported_frame", "binary protobuf frame required"))
			continue
		}
		env, decErr := protocol.DecodeAndValidateEnvelope(raw)
		release()
		if decErr != nil {
			code := "protocol_error"
			if errors.Is(decErr, protocol.ErrUnsupportedVersion) {
				code = "unsupported_version"
			}
			_ = conn.sendEnvelope(h.errorNotice("", "", code, decErr.Error()))
			continue
		}

		if conn.presence && env.GetHello() == nil && env.GetRegisterRequest() == nil && env.GetHeartbeatRequest() == nil {
			return
		}
		switch p := env.Payload.(type) {
		case *protocolv1.Envelope_Hello:
			h.handleHello(conn, &state, p.Hello)
		case *protocolv1.Envelope_RegisterRequest:
			if !h.handleRegister(ctx, conn, &state, env.MessageId, p.RegisterRequest, pongWait, &lastReadRefresh) {
				return
			}
		case *protocolv1.Envelope_HeartbeatRequest:
			if !h.handleHeartbeat(ctx, conn, state.deviceID, env.MessageId, p.HeartbeatRequest) {
				return
			}
		case *protocolv1.Envelope_DesktopQuery:
			h.desktopQuery(ctx, conn, state.deviceID, p.DesktopQuery)
		case *protocolv1.Envelope_DesktopReply:
			h.desktopReply(ctx, conn, state.deviceID, p.DesktopReply)
		case *protocolv1.Envelope_CallRequest:
			if !h.handleCallRequest(ctx, conn, state.deviceID, env.MessageId, p.CallRequest) {
				return
			}
		case *protocolv1.Envelope_CallResponse:
			if !h.handleCallResponse(ctx, conn, state.deviceID, env.MessageId, p.CallResponse) {
				return
			}
		case *protocolv1.Envelope_SessionEnd:
			if !h.handleSessionEnd(ctx, conn, state.deviceID, env.MessageId, p.SessionEnd) {
				return
			}
		case *protocolv1.Envelope_CandidateOffer:
			if !h.handleCandidateOffer(ctx, conn, state.deviceID, env.MessageId, p.CandidateOffer) {
				return
			}
		default:
			_ = conn.sendEnvelope(h.errorNotice(env.MessageId, "", "unsupported_message", "unexpected message type for signal server"))
		}
	}
}

type authCheckResult uint8

const (
	authOK authCheckResult = iota
	authRejectedContinue
	authEvictedReturn
)

func (h *Hub) requireRegisteredAndDedup(ctx context.Context, conn *clientConn, deviceID, msgID, sessionID string) authCheckResult {
	if deviceID == "" {
		_ = conn.sendEnvelope(h.errorNotice(msgID, sessionID, "unauthorized", "device must register first"))
		return authRejectedContinue
	}
	if conn.evicted.Load() || h.connection(deviceID) != conn {
		return authEvictedReturn
	}
	if dupErr := h.svc.CheckDuplicateMessage(ctx, deviceID, msgID); dupErr != nil {
		_ = conn.sendEnvelope(h.errorNotice(msgID, sessionID, "duplicate_message", dupErr.Error()))
		return authRejectedContinue
	}
	return authOK
}
