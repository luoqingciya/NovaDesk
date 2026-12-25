package wsserver

import (
	"context"
	"crypto/ed25519"
	"crypto/rand"
	"encoding/hex"
	"errors"
	"fmt"
	"log/slog"
	"net/http"
	"sync"
	"sync/atomic"
	"time"

	"github.com/gorilla/websocket"
	"github.com/luoqingciya/NovaDesk/server/internal/adapters/httpserver"
	"github.com/luoqingciya/NovaDesk/server/internal/application"
	"github.com/luoqingciya/NovaDesk/server/internal/domain"
	"github.com/luoqingciya/NovaDesk/server/internal/protocol"
	protocolv1 "github.com/luoqingciya/NovaDesk/server/internal/protocol/v1"
)

const (
	writeTimeout       = 5 * time.Second
	sweeperWriteTimout = 1 * time.Second
	preRegisterTimeout = 10 * time.Second
	maxCallTTL         = 60 * time.Second
	maxMessageSize     = 64 * 1024
)

type clientConn struct {
	desktop  desktopTicket
	presence bool
	ws       *websocket.Conn
	writeMu  sync.Mutex
}

func (c *clientConn) sendEnvelope(env *protocolv1.Envelope) error {
	return c.sendEnvelopeWithTimeout(env, writeTimeout)
}

func (c *clientConn) sendEnvelopeWithTimeout(env *protocolv1.Envelope, timeout time.Duration) error {
	raw, err := protocol.EncodeEnvelope(env)
	if err != nil {
		return err
	}
	c.writeMu.Lock()
	defer c.writeMu.Unlock()
	_ = c.ws.SetWriteDeadline(time.Now().Add(timeout))
	return c.ws.WriteMessage(websocket.BinaryMessage, raw)
}

func (c *clientConn) sendPing() error {
	c.writeMu.Lock()
	defer c.writeMu.Unlock()
	_ = c.ws.SetWriteDeadline(time.Now().Add(writeTimeout))
	return c.ws.WriteMessage(websocket.PingMessage, nil)
}

type voucherIssuer struct {
	priv       ed25519.PrivateKey
	relayURL   string
	voucherTTL time.Duration
}

type Hub struct {
	svc           *application.SignalService
	version       string
	logger        *slog.Logger
	msgSeq        atomic.Uint64
	issuer        *voucherIssuer
	limiter       *httpserver.IPLimiter
	cleaner       func(context.Context, time.Time)
	rejectedConns atomic.Uint64

	leaseMu sync.Mutex // serialize lease changes with corresponding connection changes
	mu      sync.RWMutex
	conns   map[string]*clientConn

	upgrader websocket.Upgrader
}

func (h *Hub) WithProtection(limiter *httpserver.IPLimiter, allowedOrigins []string) *Hub {
	h.limiter = limiter
	h.upgrader.CheckOrigin = httpserver.OriginChecker(allowedOrigins)
	return h
}

func (h *Hub) WithStoreCleanup(fn func(context.Context, time.Time)) *Hub {
	h.cleaner = fn
	return h
}

func (h *Hub) RejectedConnections() uint64 {
	return h.rejectedConns.Load() + h.limiter.Rejected()
}

func (h *Hub) WithVoucherIssuer(priv ed25519.PrivateKey, relayURL string, ttl time.Duration) *Hub {
	if len(priv) == ed25519.PrivateKeySize && relayURL != "" {
		if ttl <= 0 {
			ttl = 30 * time.Second
		}
		h.issuer = &voucherIssuer{
			priv:       priv,
			relayURL:   relayURL,
			voucherTTL: ttl,
		}
	}
	return h
}

func NewHub(svc *application.SignalService, version string, logger *slog.Logger) *Hub {
	if logger == nil {
		logger = slog.Default()
	}
	return &Hub{
		svc:     svc,
		version: version,
		logger:  logger,
		conns:   make(map[string]*clientConn),
		upgrader: websocket.Upgrader{
			Subprotocols:    []string{protocol.PresenceProtocol},
			ReadBufferSize:  4096,
			WriteBufferSize: 4096,
			CheckOrigin:     func(_ *http.Request) bool { return true },
		},
	}
}

func (h *Hub) StartSweeper(ctx context.Context, interval time.Duration) {
	if interval <= 0 {
		interval = 500 * time.Millisecond
	}
	go func() {
		ticker := time.NewTicker(interval)
		defer ticker.Stop()
		cleanupTicker := time.NewTicker(30 * time.Second)
		defer cleanupTicker.Stop()
		for {
			select {
			case <-ctx.Done():
				return
			case <-cleanupTicker.C:
				if h.cleaner != nil {
					h.cleaner(ctx, time.Now())
				}
			case <-ticker.C:
				expired, err := h.svc.ExpirePendingSessions(ctx)
				if err != nil {
					h.logger.Error("failed sweeping expired sessions", "error", err)
					continue
				}
				for _, rec := range expired {
					endEnv := h.newEnvelope(&protocolv1.Envelope_SessionEnd{
						SessionEnd: &protocolv1.SessionEnd{
							SessionId: rec.SessionID,
							Reason:    protocolv1.EndReason_END_REASON_TIMEOUT,
							Detail:    "call request expired",
						},
					})
					h.sendToDeviceAsync(rec.CallerID, endEnv)
					h.sendToDeviceAsync(rec.CalleeID, endEnv)
				}
			}
		}
	}()
}

func (h *Hub) ServeHTTP(w http.ResponseWriter, r *http.Request) {
	ip, ok := h.limiter.Acquire(r)
	if !ok {
		http.Error(w, "too many connections", http.StatusTooManyRequests)
		return
	}
	defer h.limiter.Release(ip)

	ws, err := h.upgrader.Upgrade(w, r, nil)
	if err != nil {
		h.rejectedConns.Add(1)
		return
	}
	ws.SetReadLimit(maxMessageSize)
	conn := &clientConn{ws: ws, presence: ws.Subprotocol() == protocol.PresenceProtocol}
	h.handleConnection(r.Context(), conn)
}

func (h *Hub) handleConnection(ctx context.Context, conn *clientConn) {
	var (
		helloDone bool
		nonce     string
		deviceID  string
	)

	defer func() {
		_ = conn.ws.Close()
		if deviceID == "" {
			return
		}
		h.leaseMu.Lock()
		removed := h.removeConnIfMatch(deviceID, conn)
		if !removed {
			h.leaseMu.Unlock()
			return
		}
		ended, err := h.svc.Unregister(context.Background(), deviceID)
		h.leaseMu.Unlock()
		if err != nil {
			h.logger.Warn("unregister on disconnect failed", "device_id", deviceID, "error", err)
			return
		}
		for _, rec := range ended {
			if deviceID == rec.CalleeID {
				h.allowDesktopWait(rec)
			}
			peerID := rec.CallerID
			if peerID == deviceID {
				peerID = rec.CalleeID
			}
			endEnv := h.newEnvelope(&protocolv1.Envelope_SessionEnd{
				SessionEnd: &protocolv1.SessionEnd{
					SessionId: rec.SessionID,
					Reason:    protocolv1.EndReason_END_REASON_PEER_OFFLINE,
					Detail:    "peer disconnected",
				},
			})
			h.sendToDevice(peerID, endEnv)
		}
	}()

	pongWait := max(h.svc.LeaseTTL()*2, 45*time.Second)
	pingInterval := max(h.svc.LeaseTTL()/2, 15*time.Second)
	// Enforce a strict pre-registration deadline so unauthenticated slowloris sockets cannot occupy slots.
	_ = conn.ws.SetReadDeadline(time.Now().Add(preRegisterTimeout))
	conn.ws.SetPongHandler(func(string) error {
		if deviceID != "" {
			return conn.ws.SetReadDeadline(time.Now().Add(pongWait))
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
		msgType, raw, err := conn.ws.ReadMessage()
		if err != nil {
			return
		}
		if deviceID != "" {
			_ = conn.ws.SetReadDeadline(time.Now().Add(pongWait))
		}
		if msgType != websocket.BinaryMessage {
			_ = conn.sendEnvelope(h.errorNotice("", "", "unsupported_frame", "binary protobuf frame required"))
			continue
		}
		env, err := protocol.DecodeAndValidateEnvelope(raw)
		if err != nil {
			code := "protocol_error"
			if errors.Is(err, protocol.ErrUnsupportedVersion) {
				code = "unsupported_version"
			}
			_ = conn.sendEnvelope(h.errorNotice("", "", code, err.Error()))
			continue
		}

		if conn.presence && env.GetHello() == nil && env.GetRegisterRequest() == nil && env.GetHeartbeatRequest() == nil {
			return
		}
		switch p := env.Payload.(type) {
		case *protocolv1.Envelope_Hello:
			accepted := p.Hello.MinProtocolVersion <= protocol.ProtocolVersionV1 &&
				p.Hello.MaxProtocolVersion >= protocol.ProtocolVersionV1
			if accepted {
				nonce = randomNonce()
				helloDone = true
			}
			selected := protocol.ProtocolVersionV1
			if !accepted {
				selected = 0
			}
			_ = conn.sendEnvelope(h.newEnvelope(&protocolv1.Envelope_HelloAck{
				HelloAck: &protocolv1.HelloAck{
					SelectedProtocolVersion: selected,
					Accepted:                accepted,
					ServerVersion:           h.version,
					ChallengeNonce:          nonce,
				},
			}))

		case *protocolv1.Envelope_RegisterRequest:
			if deviceID != "" {
				return
			}
			if !helloDone {
				_ = conn.sendEnvelope(h.errorNotice(env.MessageId, "", "handshake_required", "send hello before register"))
				continue
			}
			req := p.RegisterRequest
			if req.Nonce != nonce {
				_ = conn.sendEnvelope(h.registerFail("invalid_nonce"))
				continue
			}
			caps, capErr := protocol.CapabilitiesFromPB(req.Capabilities)
			if capErr != nil {
				_ = conn.sendEnvelope(h.registerFail("invalid_capabilities"))
				continue
			}
			if proofErr := domain.VerifyRegisterProof(req.PublicKey, req.ProofSignature, req.DeviceId, req.Nonce); proofErr != nil {
				_ = conn.sendEnvelope(h.registerFail(mapDomainErrorCode(proofErr)))
				continue
			}
			h.leaseMu.Lock()
			if conn.presence {
				caps.CanControl = false
				caps.CanHost = true
				if existing, ok, err := h.svc.GetLease(ctx, req.DeviceId); err != nil || (ok && existing.IsActive(h.svc.Now())) {
					h.leaseMu.Unlock()
					_ = conn.sendEnvelope(h.registerFail("device_in_use"))
					return
				}
			}
			lease, regErr := h.svc.Register(ctx, req.DeviceId, req.PublicKey, caps)
			if regErr == nil {
				deviceID = lease.DeviceID
				h.setConn(deviceID, conn)
			}
			h.leaseMu.Unlock()
			if regErr != nil {
				_ = conn.sendEnvelope(h.registerFail(mapDomainErrorCode(regErr)))
				continue
			}
			_ = conn.ws.SetReadDeadline(time.Now().Add(pongWait))
			_ = conn.sendEnvelope(h.newEnvelope(&protocolv1.Envelope_RegisterResponse{
				RegisterResponse: &protocolv1.RegisterResponse{
					Accepted:        true,
					LeaseTtlSeconds: uint32(h.svc.LeaseTTL().Seconds()),
				},
			}))

		case *protocolv1.Envelope_HeartbeatRequest:
			if deviceID == "" || p.HeartbeatRequest.DeviceId != deviceID {
				_ = conn.sendEnvelope(h.errorNotice(env.MessageId, "", "unauthorized", "device must register first"))
				continue
			}
			if dupErr := h.svc.CheckDuplicateMessage(ctx, deviceID, env.MessageId); dupErr != nil {
				_ = conn.sendEnvelope(h.errorNotice(env.MessageId, "", "duplicate_message", dupErr.Error()))
				continue
			}
			h.leaseMu.Lock()
			if h.connection(deviceID) != conn {
				h.leaseMu.Unlock()
				return
			}
			_, hbErr := h.svc.Heartbeat(ctx, deviceID)
			h.leaseMu.Unlock()
			if hbErr != nil {
				_ = conn.sendEnvelope(h.errorNotice(env.MessageId, "", mapDomainErrorCode(hbErr), hbErr.Error()))
				continue
			}
			_ = conn.sendEnvelope(h.newEnvelope(&protocolv1.Envelope_HeartbeatResponse{
				HeartbeatResponse: &protocolv1.HeartbeatResponse{
					LeaseTtlSeconds: uint32(h.svc.LeaseTTL().Seconds()),
					ServerTimeMs:    h.svc.Now().UnixMilli(),
				},
			}))

		case *protocolv1.Envelope_DesktopQuery:
			h.desktopQuery(ctx, conn, deviceID, p.DesktopQuery)
		case *protocolv1.Envelope_DesktopReply:
			h.desktopReply(ctx, conn, deviceID, p.DesktopReply)
		case *protocolv1.Envelope_CallRequest:
			if deviceID == "" {
				_ = conn.sendEnvelope(h.errorNotice(env.MessageId, p.CallRequest.SessionId, "unauthorized", "device must register first"))
				continue
			}
			if h.connection(deviceID) != conn {
				return
			}
			if dupErr := h.svc.CheckDuplicateMessage(ctx, deviceID, env.MessageId); dupErr != nil {
				_ = conn.sendEnvelope(h.errorNotice(env.MessageId, p.CallRequest.SessionId, "duplicate_message", dupErr.Error()))
				continue
			}
			call := p.CallRequest
			if call.CallerDeviceId != deviceID {
				_ = conn.sendEnvelope(h.errorNotice(env.MessageId, call.SessionId, "unauthorized", "caller_device_id does not match connection"))
				continue
			}
			callerLease, ok, leaseErr := h.svc.GetLease(ctx, deviceID)
			if leaseErr != nil || !ok {
				_ = conn.sendEnvelope(h.errorNotice(env.MessageId, call.SessionId, "device_offline", "caller lease missing"))
				continue
			}
			scope, scopeErr := scopeFromPB(call.RequestedScope)
			if scopeErr != nil {
				_ = conn.sendEnvelope(h.errorNotice(env.MessageId, call.SessionId, "invalid_scope", scopeErr.Error()))
				continue
			}
			ttl := 30 * time.Second
			if call.ExpiresAtMs > 0 {
				delta := time.Until(time.UnixMilli(call.ExpiresAtMs))
				if delta <= 0 {
					_ = conn.sendEnvelope(h.errorNotice(env.MessageId, call.SessionId, "session_expired", "call expires_at_ms already elapsed"))
					continue
				}
				if delta > maxCallTTL {
					delta = maxCallTTL
				}
				ttl = delta
			}
			rec, callErr := h.svc.ForwardCall(ctx, call.SessionId, call.CallerDeviceId, call.CalleeDeviceId, scope, ttl)
			if callErr != nil {
				if errors.Is(callErr, domain.ErrDeviceOffline) {
					conn.desktop.allow(call.SessionId, call.CalleeDeviceId)
				}
				_ = conn.sendEnvelope(h.errorNotice(env.MessageId, call.SessionId, mapDomainErrorCode(callErr), callErr.Error()))
				continue
			}
			// Never send access proofs or a relay grant to a presence-only agent.
			target := h.connection(rec.CalleeID)
			if target != nil && target.presence {
				if _, err := h.svc.RespondCall(ctx, rec.SessionID, rec.CalleeID, domain.DecisionReject, domain.ScopeUnspecified); err != nil {
					_ = conn.sendEnvelope(h.errorNotice(env.MessageId, rec.SessionID, mapDomainErrorCode(err), err.Error()))
					continue
				}
				conn.desktop.allow(rec.SessionID, rec.CalleeID)
				_ = conn.sendEnvelope(h.newEnvelope(&protocolv1.Envelope_CallResponse{
					CallResponse: &protocolv1.CallResponse{SessionId: rec.SessionID, Decision: protocolv1.CallDecision_CALL_DECISION_REJECT, Reason: "desktop_not_ready"},
				}))
				continue
			}
			forwarded := h.newEnvelope(&protocolv1.Envelope_CallRequest{
				CallRequest: &protocolv1.CallRequest{
					SessionId:           rec.SessionID,
					CallerDeviceId:      rec.CallerID,
					CalleeDeviceId:      rec.CalleeID,
					RequestedScope:      call.RequestedScope,
					ExpiresAtMs:         rec.ExpiresAt.UnixMilli(),
					CallerPublicKey:     append([]byte(nil), callerLease.PublicKey...),
					AccessPasswordProof: append([]byte(nil), call.AccessPasswordProof...),
				},
			})
			if target == nil || target.sendEnvelope(forwarded) != nil {
				conn.desktop.allow(rec.SessionID, rec.CalleeID)
				_, _ = h.svc.EndSession(ctx, rec.SessionID, "")
				_ = conn.sendEnvelope(h.errorNotice(env.MessageId, rec.SessionID, "device_offline", "callee connection unavailable"))
			}

		case *protocolv1.Envelope_CallResponse:
			if deviceID == "" {
				_ = conn.sendEnvelope(h.errorNotice(env.MessageId, p.CallResponse.SessionId, "unauthorized", "device must register first"))
				continue
			}
			if h.connection(deviceID) != conn {
				return
			}
			if dupErr := h.svc.CheckDuplicateMessage(ctx, deviceID, env.MessageId); dupErr != nil {
				_ = conn.sendEnvelope(h.errorNotice(env.MessageId, p.CallResponse.SessionId, "duplicate_message", dupErr.Error()))
				continue
			}
			resp := p.CallResponse
			decision, granted, decErr := decisionFromPB(resp.Decision, resp.GrantedScope)
			if decErr != nil {
				_ = conn.sendEnvelope(h.errorNotice(env.MessageId, resp.SessionId, "invalid_decision", decErr.Error()))
				continue
			}
			rec, respErr := h.svc.RespondCall(ctx, resp.SessionId, deviceID, decision, granted)
			if respErr != nil {
				_ = conn.sendEnvelope(h.errorNotice(env.MessageId, resp.SessionId, mapDomainErrorCode(respErr), respErr.Error()))
				continue
			}
			if decision == domain.DecisionReject && (resp.Reason == "desktop_unavailable" || resp.Reason == "device_busy_or_controller_only") {
				h.allowDesktopWait(rec)
			}
			var calleePubKey []byte
			if calleeLease, ok, leaseErr := h.svc.GetLease(ctx, rec.CalleeID); leaseErr == nil && ok {
				calleePubKey = append([]byte(nil), calleeLease.PublicKey...)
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
				_ = conn.sendEnvelope(h.errorNotice(env.MessageId, rec.SessionID, "device_offline", "caller disconnected"))
				continue
			}
			if h.issuer != nil && rec.Status == domain.StatusActive {
				h.issueRelayGrants(rec)
			}

		case *protocolv1.Envelope_SessionEnd:
			if deviceID == "" {
				_ = conn.sendEnvelope(h.errorNotice(env.MessageId, p.SessionEnd.SessionId, "unauthorized", "device must register first"))
				continue
			}
			if h.connection(deviceID) != conn {
				return
			}
			if dupErr := h.svc.CheckDuplicateMessage(ctx, deviceID, env.MessageId); dupErr != nil {
				_ = conn.sendEnvelope(h.errorNotice(env.MessageId, p.SessionEnd.SessionId, "duplicate_message", dupErr.Error()))
				continue
			}
			end := p.SessionEnd
			prev, prevOk, _ := h.svc.GetSession(ctx, end.SessionId)
			rec, endErr := h.svc.EndSession(ctx, end.SessionId, deviceID)
			if endErr != nil {
				_ = conn.sendEnvelope(h.errorNotice(env.MessageId, end.SessionId, mapDomainErrorCode(endErr), endErr.Error()))
				continue
			}
			if prevOk && prev.Status == domain.StatusEnded {
				continue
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

		case *protocolv1.Envelope_CandidateOffer:
			if deviceID == "" {
				_ = conn.sendEnvelope(h.errorNotice(env.MessageId, p.CandidateOffer.SessionId, "unauthorized", "device must register first"))
				continue
			}
			if h.connection(deviceID) != conn {
				return
			}
			if dupErr := h.svc.CheckDuplicateMessage(ctx, deviceID, env.MessageId); dupErr != nil {
				_ = conn.sendEnvelope(h.errorNotice(env.MessageId, p.CandidateOffer.SessionId, "duplicate_message", dupErr.Error()))
				continue
			}
			offer := p.CandidateOffer
			if offer.SenderDeviceId != deviceID {
				_ = conn.sendEnvelope(h.errorNotice(env.MessageId, offer.SessionId, "unauthorized", "sender_device_id does not match connection"))
				continue
			}
			rec, ok, sessErr := h.svc.GetSession(ctx, offer.SessionId)
			if sessErr != nil {
				_ = conn.sendEnvelope(h.errorNotice(env.MessageId, offer.SessionId, "internal_error", sessErr.Error()))
				continue
			}
			if !ok {
				_ = conn.sendEnvelope(h.errorNotice(env.MessageId, offer.SessionId, "session_not_found", "session does not exist"))
				continue
			}
			if rec.Status != domain.StatusActive {
				_ = conn.sendEnvelope(h.errorNotice(env.MessageId, offer.SessionId, "session_not_active", "candidate offer requires an active session"))
				continue
			}
			if deviceID != rec.CallerID && deviceID != rec.CalleeID {
				_ = conn.sendEnvelope(h.errorNotice(env.MessageId, offer.SessionId, "unauthorized", "device is not a participant in session"))
				continue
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
				_ = conn.sendEnvelope(h.errorNotice(env.MessageId, rec.SessionID, "device_offline", "peer connection unavailable"))
			}

		default:
			_ = conn.sendEnvelope(h.errorNotice(env.MessageId, "", "unsupported_message", "unexpected message type for signal server"))
		}
	}
}

func (h *Hub) setConn(deviceID string, conn *clientConn) {
	h.mu.Lock()
	prev := h.conns[deviceID]
	h.conns[deviceID] = conn
	h.mu.Unlock()
	if prev != nil && prev != conn {
		_ = prev.ws.Close()
	}
}

func (h *Hub) removeConnIfMatch(deviceID string, conn *clientConn) bool {
	h.mu.Lock()
	defer h.mu.Unlock()
	cur, ok := h.conns[deviceID]
	if ok && cur == conn {
		delete(h.conns, deviceID)
		return true
	}
	return false
}

func (h *Hub) connection(deviceID string) *clientConn {
	h.mu.RLock()
	defer h.mu.RUnlock()
	return h.conns[deviceID]
}

func (h *Hub) sendToDevice(deviceID string, env *protocolv1.Envelope) bool {
	conn := h.connection(deviceID)
	if conn == nil {
		return false
	}
	return conn.sendEnvelope(env) == nil
}

// sendToDeviceAsync delivers best-effort sweeper notifications without letting a
// stalled TCP peer freeze the pending-session expiration loop.
func (h *Hub) sendToDeviceAsync(deviceID string, env *protocolv1.Envelope) {
	conn := h.connection(deviceID)
	if conn == nil {
		return
	}
	go func() {
		_ = conn.sendEnvelopeWithTimeout(env, sweeperWriteTimout)
	}()
}

// CloseAll closes all active signaling WebSockets during graceful server shutdown.
func (h *Hub) CloseAll() {
	h.mu.Lock()
	conns := make([]*clientConn, 0, len(h.conns))
	for _, c := range h.conns {
		conns = append(conns, c)
	}
	h.mu.Unlock()
	for _, c := range conns {
		_ = c.ws.Close()
	}
}

func (h *Hub) newEnvelope(payload isEnvelopePayload) *protocolv1.Envelope {
	seq := h.msgSeq.Add(1)
	env := &protocolv1.Envelope{
		ProtocolVersion: protocol.ProtocolVersionV1,
		MessageId:       fmt.Sprintf("srv-%d", seq),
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

type isEnvelopePayload interface{}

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

func randomNonce() string {
	buf := make([]byte, 16)
	_, _ = rand.Read(buf)
	return hex.EncodeToString(buf)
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
