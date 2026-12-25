package relayws

import (
	"bytes"
	"context"
	"crypto/ed25519"
	"errors"
	"fmt"
	"io"
	"log/slog"
	"net/http"
	"sync"
	"sync/atomic"
	"time"

	"github.com/gorilla/websocket"
	"github.com/luoqingciya/NovaDesk/server/internal/adapters/httpserver"
	"github.com/luoqingciya/NovaDesk/server/internal/domain"
	"github.com/luoqingciya/NovaDesk/server/internal/protocol"
	protocolv1 "github.com/luoqingciya/NovaDesk/server/internal/protocol/v1"
)

const (
	writeTimeout        = 10 * time.Second
	defaultPingInterval = 15 * time.Second
	defaultPongWait     = 45 * time.Second
	maxPreAuthPacket    = 64 * 1024       // 64 KiB cap before voucher authentication
	maxRelayPacket      = 4 * 1024 * 1024 // 4 MiB max opaque ciphertext frame
)

type relayConn struct {
	ws      *websocket.Conn
	writeMu sync.Mutex
	role    domain.RelayRole
}

func (c *relayConn) sendEnvelope(env *protocolv1.Envelope) error {
	raw, err := protocol.EncodeEnvelope(env)
	if err != nil {
		return err
	}
	c.writeMu.Lock()
	defer c.writeMu.Unlock()
	_ = c.ws.SetWriteDeadline(time.Now().Add(writeTimeout))
	return c.ws.WriteMessage(websocket.BinaryMessage, raw)
}

func (c *relayConn) sendBinary(raw []byte) error {
	c.writeMu.Lock()
	defer c.writeMu.Unlock()
	_ = c.ws.SetWriteDeadline(time.Now().Add(writeTimeout))
	return c.ws.WriteMessage(websocket.BinaryMessage, raw)
}

func (c *relayConn) sendPing() error {
	c.writeMu.Lock()
	defer c.writeMu.Unlock()
	_ = c.ws.SetWriteDeadline(time.Now().Add(writeTimeout))
	return c.ws.WriteMessage(websocket.PingMessage, nil)
}

type sessionPair struct {
	controller   *relayConn
	host         *relayConn
	readyCh      chan struct{}
	bothAuthedCh chan struct{}
	closedCh     chan struct{}
	ctrlAuthed   bool
	hostAuthed   bool
	closed       bool
}

type byteLimiter struct {
	mu         sync.Mutex
	ratePerSec int64
	maxBurst   float64
	tokens     float64
	lastRefill time.Time
}

func newByteLimiter(ratePerSec int64) *byteLimiter {
	maxBurst := float64(ratePerSec)
	if ratePerSec > 0 && maxBurst < float64(maxRelayPacket) {
		maxBurst = float64(maxRelayPacket)
	}
	return &byteLimiter{
		ratePerSec: ratePerSec,
		maxBurst:   maxBurst,
		tokens:     maxBurst,
		lastRefill: time.Now(),
	}
}

func (b *byteLimiter) wait(pairClosed <-chan struct{}, serverStop <-chan struct{}, n int) bool {
	if b.ratePerSec <= 0 || n <= 0 {
		return true
	}
	need := float64(n)
	for {
		b.mu.Lock()
		now := time.Now()
		elapsed := now.Sub(b.lastRefill).Seconds()
		if elapsed > 0 {
			b.tokens += elapsed * float64(b.ratePerSec)
			if b.tokens > b.maxBurst {
				b.tokens = b.maxBurst
			}
			b.lastRefill = now
		}
		if b.tokens >= need {
			b.tokens -= need
			b.mu.Unlock()
			return true
		}
		waitSecs := (need - b.tokens) / float64(b.ratePerSec)
		b.mu.Unlock()
		sleepDur := time.Duration(waitSecs * float64(time.Second))
		if sleepDur < time.Millisecond {
			sleepDur = time.Millisecond
		}
		timer := time.NewTimer(sleepDur)
		select {
		case <-pairClosed:
			timer.Stop()
			return false
		case <-serverStop:
			timer.Stop()
			return false
		case <-timer.C:
		}
	}
}

type Hub struct {
	verifyKey       ed25519.PublicKey
	pairWaitTimeout time.Duration
	pingInterval    time.Duration
	pongWait        time.Duration
	maxBytesPerSec  int64
	logger          *slog.Logger
	msgSeq          atomic.Uint64
	bytesForwarded  atomic.Uint64
	rejectedConns   atomic.Uint64
	limiter         *httpserver.IPLimiter
	now             func() time.Time

	stopOnce sync.Once
	stopCh   chan struct{}

	consumedMu sync.Mutex
	consumed   map[string]int64

	mu       sync.Mutex
	sessions map[string]*sessionPair

	upgrader websocket.Upgrader
}

func (h *Hub) WithProtection(limiter *httpserver.IPLimiter, allowedOrigins []string) *Hub {
	h.limiter = limiter
	h.upgrader.CheckOrigin = httpserver.OriginChecker(allowedOrigins)
	return h
}

func (h *Hub) StartSweeper(ctx context.Context, interval time.Duration) {
	if interval <= 0 {
		interval = 30 * time.Second
	}
	go func() {
		ticker := time.NewTicker(interval)
		defer ticker.Stop()
		for {
			select {
			case <-ctx.Done():
				return
			case <-ticker.C:
				h.pruneConsumedVouchers()
			}
		}
	}()
}

func (h *Hub) pruneConsumedVouchers() {
	nowMs := h.now().UnixMilli()
	h.consumedMu.Lock()
	defer h.consumedMu.Unlock()
	for k, exp := range h.consumed {
		if nowMs > exp {
			delete(h.consumed, k)
		}
	}
}

// CloseAll drains and closes every active or waiting relay session on server shutdown.
func (h *Hub) CloseAll() {
	h.stopOnce.Do(func() {
		close(h.stopCh)
	})
	h.mu.Lock()
	pairs := make([]*sessionPair, 0, len(h.sessions))
	for id, pair := range h.sessions {
		if !pair.closed {
			pair.closed = true
			closeIfOpen(pair.readyCh)
			closeIfOpen(pair.bothAuthedCh)
			closeIfOpen(pair.closedCh)
		}
		pairs = append(pairs, pair)
		delete(h.sessions, id)
	}
	h.mu.Unlock()

	for _, pair := range pairs {
		if pair.controller != nil {
			_ = pair.controller.ws.Close()
		}
		if pair.host != nil {
			_ = pair.host.ws.Close()
		}
	}
}

func (h *Hub) Metrics() (bytesForwarded, rejectedConns uint64) {
	return h.bytesForwarded.Load(), h.rejectedConns.Load() + h.limiter.Rejected()
}

func NewHub(verifyKey ed25519.PublicKey, pairWaitTimeout time.Duration, maxBytesPerSec int64, logger *slog.Logger) *Hub {
	if pairWaitTimeout <= 0 {
		pairWaitTimeout = 15 * time.Second
	}
	if maxBytesPerSec <= 0 {
		maxBytesPerSec = 20 * 1024 * 1024
	}
	if logger == nil {
		logger = slog.Default()
	}
	return &Hub{
		verifyKey:       verifyKey,
		pairWaitTimeout: pairWaitTimeout,
		pingInterval:    defaultPingInterval,
		pongWait:        defaultPongWait,
		maxBytesPerSec:  maxBytesPerSec,
		logger:          logger,
		now:             time.Now,
		stopCh:          make(chan struct{}),
		consumed:        make(map[string]int64),
		sessions:        make(map[string]*sessionPair),
		upgrader: websocket.Upgrader{
			ReadBufferSize:  64 * 1024,
			WriteBufferSize: 64 * 1024,
			WriteBufferPool: &sync.Pool{},
			CheckOrigin:     func(_ *http.Request) bool { return true },
		},
	}
}

func (h *Hub) Stats() (activeRelays int, waitingPeers int) {
	h.mu.Lock()
	defer h.mu.Unlock()
	for _, pair := range h.sessions {
		if pair.closed {
			continue
		}
		if pair.controller != nil && pair.host != nil {
			activeRelays++
		} else {
			waitingPeers++
		}
	}
	return activeRelays, waitingPeers
}

func (h *Hub) ServeHTTP(w http.ResponseWriter, r *http.Request) {
	if len(h.verifyKey) != ed25519.PublicKeySize {
		http.Error(w, "relay verify key not configured", http.StatusServiceUnavailable)
		return
	}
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
	ws.SetReadLimit(maxPreAuthPacket)
	h.handleConn(ws)
}

func (h *Hub) handleConn(ws *websocket.Conn) {
	conn := &relayConn{ws: ws}
	defer func() { _ = ws.Close() }()

	// Step 1: Receive RelayAuthRequest within pairWaitTimeout
	_ = ws.SetReadDeadline(h.now().Add(h.pairWaitTimeout))
	msgType, raw, err := ws.ReadMessage()
	if err != nil || msgType != websocket.BinaryMessage {
		return
	}
	env, err := protocol.DecodeAndValidateEnvelope(raw)
	if err != nil {
		_ = conn.sendEnvelope(h.authFail("protocol_error", err.Error()))
		return
	}
	authReq := env.GetRelayAuthRequest()
	if authReq == nil {
		_ = conn.sendEnvelope(h.authFail("auth_required", "expected RelayAuthRequest"))
		return
	}
	role := domain.RelayRole(authReq.Role)
	claims, err := domain.VerifyRelayVoucher(
		h.verifyKey,
		authReq.Voucher,
		authReq.SessionId,
		authReq.DeviceId,
		role,
		h.now(),
	)
	if err != nil {
		_ = conn.sendEnvelope(h.authFail(mapVoucherErr(err), err.Error()))
		return
	}
	if !h.markVoucherConsumed(claims.TokenID, claims.ExpiresAtMs) {
		_ = conn.sendEnvelope(h.authFail("voucher_replayed", "relay voucher already used"))
		return
	}

	ws.SetReadLimit(maxRelayPacket)
	conn.role = role
	pair, pairedNow, err := h.registerPeer(claims.SessionID, conn)
	if err != nil {
		_ = conn.sendEnvelope(h.authFail("role_occupied", err.Error()))
		return
	}
	defer h.cleanupSession(claims.SessionID, pair)

	if !pairedNow {
		// Wait for peer to pair before forwarding frames
		timer := time.NewTimer(h.pairWaitTimeout)
		defer timer.Stop()
		select {
		case <-pair.readyCh:
		case <-h.stopCh:
			return
		case <-timer.C:
			if h.claimPairTimeout(claims.SessionID, pair) {
				_ = conn.sendEnvelope(h.authFail("pair_timeout", "peer did not join relay in time"))
				return
			}
		}
	}

	peer := h.getPeer(pair, role)
	if peer == nil {
		return
	}

	if err := conn.sendEnvelope(h.authSuccess()); err != nil {
		return
	}

	// Two-phase barrier: ensure both peers have transmitted RelayAuthResponse before
	// either side forwards opaque E2E ciphertext onto the partner's socket.
	if !h.awaitBothAuthed(pair, role) {
		return
	}

	// Enable Ping/Pong keepalive for paired relay forwarding loop
	pongWait := h.pongWait
	if pongWait <= 0 {
		pongWait = defaultPongWait
	}
	pingInterval := h.pingInterval
	if pingInterval <= 0 {
		pingInterval = defaultPingInterval
	}
	_ = ws.SetReadDeadline(time.Now().Add(pongWait))
	ws.SetPongHandler(func(string) error {
		return ws.SetReadDeadline(time.Now().Add(pongWait))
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
			case <-pair.closedCh:
				return
			case <-h.stopCh:
				return
			case <-ticker.C:
				if err := conn.sendPing(); err != nil {
					_ = ws.Close()
					return
				}
			}
		}
	}()
	limiter := newByteLimiter(h.maxBytesPerSec)
	var frameBuf bytes.Buffer

	for {
		mType, reader, readErr := ws.NextReader()
		if readErr != nil {
			return
		}
		_ = ws.SetReadDeadline(time.Now().Add(pongWait))
		if mType != websocket.BinaryMessage {
			_, _ = io.Copy(io.Discard, reader)
			continue
		}
		frameBuf.Reset()
		if _, copyErr := io.Copy(&frameBuf, reader); copyErr != nil {
			return
		}
		frame := frameBuf.Bytes()
		if !limiter.wait(pair.closedCh, h.stopCh, len(frame)) {
			return
		}
		if sendErr := peer.sendBinary(frame); sendErr != nil {
			return
		}
		h.bytesForwarded.Add(uint64(len(frame)))
		if frameBuf.Cap() > 512*1024 && len(frame) < 64*1024 {
			frameBuf = bytes.Buffer{}
		}
	}
}

func (h *Hub) markVoucherConsumed(tokenID string, expiresAtMs int64) bool {
	h.consumedMu.Lock()
	defer h.consumedMu.Unlock()
	if len(h.consumed) > 16384 {
		nowMs := h.now().UnixMilli()
		for k, exp := range h.consumed {
			if nowMs > exp {
				delete(h.consumed, k)
			}
		}
	}
	if _, exists := h.consumed[tokenID]; exists {
		return false
	}
	h.consumed[tokenID] = expiresAtMs
	return true
}

func (h *Hub) registerPeer(sessionID string, conn *relayConn) (*sessionPair, bool, error) {
	h.mu.Lock()
	defer h.mu.Unlock()
	pair, exists := h.sessions[sessionID]
	if !exists {
		pair = &sessionPair{
			readyCh:      make(chan struct{}),
			bothAuthedCh: make(chan struct{}),
			closedCh:     make(chan struct{}),
		}
		h.sessions[sessionID] = pair
	}
	if pair.closed {
		return nil, false, errors.New("relay session already closed")
	}
	switch conn.role {
	case domain.RoleController:
		if pair.controller != nil {
			return nil, false, errors.New("controller slot already occupied")
		}
		pair.controller = conn
	case domain.RoleHost:
		if pair.host != nil {
			return nil, false, errors.New("host slot already occupied")
		}
		pair.host = conn
	default:
		return nil, false, errors.New("invalid relay role")
	}

	pairedNow := pair.controller != nil && pair.host != nil
	if pairedNow {
		closeIfOpen(pair.readyCh)
	}
	return pair, pairedNow, nil
}

// claimPairTimeout atomically closes an unpaired session on timeout.
// Returns false if the partner actually arrived before the lock was acquired.
func (h *Hub) claimPairTimeout(sessionID string, pair *sessionPair) bool {
	h.mu.Lock()
	defer h.mu.Unlock()
	if pair.closed {
		return false
	}
	if pair.controller != nil && pair.host != nil {
		return false
	}
	pair.closed = true
	if cur, ok := h.sessions[sessionID]; ok && cur == pair {
		delete(h.sessions, sessionID)
	}
	closeIfOpen(pair.readyCh)
	closeIfOpen(pair.bothAuthedCh)
	closeIfOpen(pair.closedCh)
	return true
}

func (h *Hub) awaitBothAuthed(pair *sessionPair, role domain.RelayRole) bool {
	h.mu.Lock()
	if pair.closed {
		h.mu.Unlock()
		return false
	}
	if role == domain.RoleController {
		pair.ctrlAuthed = true
	} else {
		pair.hostAuthed = true
	}
	if pair.ctrlAuthed && pair.hostAuthed {
		closeIfOpen(pair.bothAuthedCh)
		h.mu.Unlock()
		return true
	}
	h.mu.Unlock()

	timer := time.NewTimer(h.pairWaitTimeout)
	defer timer.Stop()
	select {
	case <-pair.bothAuthedCh:
		return !h.isPairClosed(pair)
	case <-pair.closedCh:
		return false
	case <-h.stopCh:
		return false
	case <-timer.C:
		return false
	}
}

func (h *Hub) getPeer(pair *sessionPair, selfRole domain.RelayRole) *relayConn {
	h.mu.Lock()
	defer h.mu.Unlock()
	if pair.closed {
		return nil
	}
	if selfRole == domain.RoleController {
		return pair.host
	}
	return pair.controller
}

func (h *Hub) cleanupSession(sessionID string, pair *sessionPair) {
	h.mu.Lock()
	if !pair.closed {
		pair.closed = true
		if cur, ok := h.sessions[sessionID]; ok && cur == pair {
			delete(h.sessions, sessionID)
		}
		closeIfOpen(pair.readyCh)
		closeIfOpen(pair.bothAuthedCh)
		closeIfOpen(pair.closedCh)
	}
	ctrl := pair.controller
	host := pair.host
	h.mu.Unlock()

	if ctrl != nil {
		_ = ctrl.ws.Close()
	}
	if host != nil {
		_ = host.ws.Close()
	}
}

func closeIfOpen(ch chan struct{}) {
	select {
	case <-ch:
	default:
		close(ch)
	}
}

func (h *Hub) isPairClosed(pair *sessionPair) bool {
	h.mu.Lock()
	defer h.mu.Unlock()
	return pair.closed
}

func (h *Hub) authSuccess() *protocolv1.Envelope {
	return h.newEnvelope(&protocolv1.Envelope_RelayAuthResponse{
		RelayAuthResponse: &protocolv1.RelayAuthResponse{
			Accepted: true,
			Paired:   true,
			Detail:   "paired",
		},
	})
}

func (h *Hub) authFail(code, detail string) *protocolv1.Envelope {
	return h.newEnvelope(&protocolv1.Envelope_RelayAuthResponse{
		RelayAuthResponse: &protocolv1.RelayAuthResponse{
			Accepted:  false,
			Paired:    false,
			ErrorCode: code,
			Detail:    detail,
		},
	})
}

func (h *Hub) newEnvelope(payload *protocolv1.Envelope_RelayAuthResponse) *protocolv1.Envelope {
	seq := h.msgSeq.Add(1)
	return &protocolv1.Envelope{
		ProtocolVersion: protocol.ProtocolVersionV1,
		MessageId:       fmt.Sprintf("rly-%d", seq),
		TimestampMs:     h.now().UnixMilli(),
		Payload:         payload,
	}
}

func mapVoucherErr(err error) string {
	switch {
	case errors.Is(err, domain.ErrVoucherExpired):
		return "voucher_expired"
	case errors.Is(err, domain.ErrVoucherMismatch):
		return "voucher_mismatch"
	default:
		return "invalid_voucher"
	}
}
