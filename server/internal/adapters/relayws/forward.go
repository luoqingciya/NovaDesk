package relayws

import (
	"io"
	"time"

	"github.com/gorilla/websocket"
	"github.com/luoqingciya/NovaDesk/server/internal/domain"
	"github.com/luoqingciya/NovaDesk/server/internal/protocol"
)

// byteLimiter enforces per-connection throughput caps. Owned exclusively by a single
// forwarding goroutine so no mutex is needed on the hot path.
type byteLimiter struct {
	ratePerSec int64
	maxBurst   float64
	tokens     float64
	lastRefill time.Time
	nowFn      func() time.Time
	timer      *time.Timer
}

func newByteLimiter(ratePerSec int64) *byteLimiter {
	return newByteLimiterWithClock(ratePerSec, time.Now)
}

func newByteLimiterWithClock(ratePerSec int64, nowFn func() time.Time) *byteLimiter {
	if nowFn == nil {
		nowFn = time.Now
	}
	maxBurst := float64(ratePerSec)
	if ratePerSec > 0 && maxBurst < float64(maxRelayPacket) {
		maxBurst = float64(maxRelayPacket)
	}
	return &byteLimiter{
		ratePerSec: ratePerSec,
		maxBurst:   maxBurst,
		tokens:     maxBurst,
		lastRefill: nowFn(),
		nowFn:      nowFn,
	}
}

func (b *byteLimiter) close() {
	if b.timer != nil {
		b.timer.Stop()
	}
}

func (b *byteLimiter) wait(pairClosed <-chan struct{}, serverStop <-chan struct{}, n int) bool {
	if b.ratePerSec <= 0 || n <= 0 {
		return true
	}
	return b.waitAt(b.nowFn(), pairClosed, serverStop, n)
}

func (b *byteLimiter) waitAt(now time.Time, pairClosed <-chan struct{}, serverStop <-chan struct{}, n int) bool {
	if b.ratePerSec <= 0 || n <= 0 {
		return true
	}
	need := float64(n)
	for {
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
			return true
		}
		waitSecs := (need - b.tokens) / float64(b.ratePerSec)
		sleepDur := time.Duration(waitSecs * float64(time.Second))
		if sleepDur < time.Millisecond {
			sleepDur = time.Millisecond
		}
		if b.timer == nil {
			b.timer = time.NewTimer(sleepDur)
		} else {
			b.timer.Reset(sleepDur)
		}
		select {
		case <-pairClosed:
			if !b.timer.Stop() {
				select {
				case <-b.timer.C:
				default:
				}
			}
			return false
		case <-serverStop:
			if !b.timer.Stop() {
				select {
				case <-b.timer.C:
				default:
				}
			}
			return false
		case <-b.timer.C:
			now = b.nowFn()
		}
	}
}

func (h *Hub) handleConn(ws *websocket.Conn) {
	conn := &relayConn{ws: ws}
	defer func() { _ = ws.Close() }()

	// Step 1: Receive RelayAuthRequest within pairWaitTimeout.
	now := h.now()
	_ = ws.SetReadDeadline(now.Add(h.pairWaitTimeout))
	msgType, raw, err := ws.ReadMessage()
	if err != nil || msgType != websocket.BinaryMessage {
		return
	}
	now = h.now()
	env, err := protocol.DecodeAndValidateEnvelope(raw)
	if err != nil {
		_ = conn.sendEnvelope(h.authFail("protocol_error", err.Error()), now)
		return
	}
	authReq := env.GetRelayAuthRequest()
	if authReq == nil {
		_ = conn.sendEnvelope(h.authFail("auth_required", "expected RelayAuthRequest"), now)
		return
	}
	role := domain.RelayRole(authReq.Role)
	claims, err := domain.VerifyRelayVoucher(
		h.verifyKey,
		authReq.Voucher,
		authReq.SessionId,
		authReq.DeviceId,
		role,
		now,
	)
	if err != nil {
		_ = conn.sendEnvelope(h.authFail(mapVoucherErr(err), err.Error()), now)
		return
	}
	if !h.markVoucherConsumed(claims.TokenID, claims.ExpiresAtMs) {
		_ = conn.sendEnvelope(h.authFail("voucher_replayed", "relay voucher already used"), now)
		return
	}

	ws.SetReadLimit(maxRelayPacket)
	conn.role = role
	pair, pairedNow, err := h.registerPeer(claims.SessionID, conn)
	if err != nil {
		_ = conn.sendEnvelope(h.authFail("role_occupied", err.Error()), h.now())
		return
	}
	defer h.cleanupSession(claims.SessionID, pair)

	if !pairedNow {
		timer := time.NewTimer(h.pairWaitTimeout)
		defer timer.Stop()
		select {
		case <-pair.readyCh:
		case <-h.stopCh:
			return
		case <-timer.C:
			if h.claimPairTimeout(claims.SessionID, pair) {
				_ = conn.sendEnvelope(h.authFail("pair_timeout", "peer did not join relay in time"), h.now())
				return
			}
		}
	}

	peer := h.getPeer(pair, role)
	if peer == nil {
		return
	}

	if err := conn.sendEnvelope(h.authSuccess(), h.now()); err != nil {
		return
	}

	// Two-phase barrier: ensure both peers have transmitted RelayAuthResponse before
	// either side forwards opaque E2E ciphertext onto the partner's socket.
	if !h.awaitBothAuthed(pair, role) {
		return
	}

	pongWait := h.pongWait
	if pongWait <= 0 {
		pongWait = defaultPongWait
	}
	pingInterval := h.pingInterval
	if pingInterval <= 0 {
		pingInterval = defaultPingInterval
	}
	readRefreshStep := pongWait / 4
	if readRefreshStep > 5*time.Second {
		readRefreshStep = 5 * time.Second
	}

	lastReadRefresh := h.now()
	_ = ws.SetReadDeadline(lastReadRefresh.Add(pongWait))
	ws.SetPongHandler(func(string) error {
		return ws.SetReadDeadline(h.now().Add(pongWait))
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
				if err := conn.sendPing(h.now()); err != nil {
					_ = ws.Close()
					return
				}
			}
		}
	}()

	limiter := newByteLimiterWithClock(h.maxBytesPerSec, h.now)
	defer limiter.close()

	basePtr := borrowBaseFrameBuf()
	defer releaseBaseFrameBuf(basePtr)
	baseBuf := *basePtr

	shardIdx := h.connSeq.Add(1) & 63
	counter := &h.bytesForwarded[shardIdx].n

	for {
		mType, reader, readErr := ws.NextReader()
		if readErr != nil {
			return
		}
		now = h.now()
		if now.Sub(lastReadRefresh) >= readRefreshStep {
			lastReadRefresh = now
			_ = ws.SetReadDeadline(now.Add(pongWait))
		}
		if mType != websocket.BinaryMessage {
			_, _ = io.Copy(io.Discard, reader)
			continue
		}
		frame, spilled, tier, frameErr := readRelayFrame(reader, baseBuf)
		if frameErr != nil {
			return
		}
		if !limiter.waitAt(now, pair.closedCh, h.stopCh, len(frame)) {
			releaseSpillBuf(tier, spilled)
			return
		}
		sendErr := peer.sendBinary(frame, now)
		frameLen := uint64(len(frame))
		releaseSpillBuf(tier, spilled)
		if sendErr != nil {
			return
		}
		counter.Add(frameLen)
	}
}
