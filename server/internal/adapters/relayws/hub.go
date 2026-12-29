package relayws

import (
	"context"
	"crypto/ed25519"
	"log/slog"
	"net/http"
	"sync"
	"sync/atomic"
	"time"

	"github.com/gorilla/websocket"
	"github.com/luoqingciya/NovaDesk/server/internal/adapters/httpserver"
)

const (
	writeTimeout        = 10 * time.Second
	defaultPingInterval = 15 * time.Second
	defaultPongWait     = 45 * time.Second
	maxPreAuthPacket    = 64 * 1024       // 64 KiB cap before voucher authentication
	maxRelayPacket      = 4 * 1024 * 1024 // 4 MiB max opaque ciphertext frame
	inlinePruneCooldown = 5_000           // ms between inline consumed-voucher sweeps
)

type byteCounterShard struct {
	n atomic.Uint64
	_ [56]byte
}

type Hub struct {
	verifyKey       ed25519.PublicKey
	pairWaitTimeout time.Duration
	pingInterval    time.Duration
	pongWait        time.Duration
	maxBytesPerSec  int64
	logger          *slog.Logger
	msgSeq          atomic.Uint64
	connSeq         atomic.Uint64
	bytesForwarded  [64]byteCounterShard
	rejectedConns   atomic.Uint64
	activeRelays    atomic.Int64
	waitingPeers    atomic.Int64
	closing         atomic.Bool
	limiter         *httpserver.IPLimiter
	now             func() time.Time

	stopOnce sync.Once
	stopCh   chan struct{}

	consumedMu        sync.Mutex
	consumed          map[string]int64
	lastInlinePruneMs int64

	mu        sync.Mutex
	closed    bool
	sessions  map[string]*sessionPair
	liveConns map[*websocket.Conn]struct{}

	upgrader websocket.Upgrader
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
		liveConns:       make(map[*websocket.Conn]struct{}),
		upgrader: websocket.Upgrader{
			// Dedicated 64 KiB read/write buffers avoid gorilla/websocket's per-WriteMessage
			// WriteBufferPool interface-boxing allocation on active paired media streams.
			ReadBufferSize:  64 * 1024,
			WriteBufferSize: 64 * 1024,
			CheckOrigin:     func(_ *http.Request) bool { return true },
		},
	}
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

// CloseAll drains and closes every active, waiting, or pre-auth relay socket on shutdown.
func (h *Hub) CloseAll() {
	h.closing.Store(true)
	h.stopOnce.Do(func() {
		close(h.stopCh)
	})

	h.mu.Lock()
	h.closed = true
	sockets := make(map[*websocket.Conn]struct{}, len(h.liveConns)+len(h.sessions)*2)
	for ws := range h.liveConns {
		sockets[ws] = struct{}{}
	}
	clear(h.liveConns)

	for id, pair := range h.sessions {
		if !pair.closed {
			pair.closed = true
			closeIfOpen(pair.readyCh)
			closeIfOpen(pair.bothAuthedCh)
			closeIfOpen(pair.closedCh)
		}
		if pair.controller != nil {
			sockets[pair.controller.ws] = struct{}{}
		}
		if pair.host != nil {
			sockets[pair.host.ws] = struct{}{}
		}
		delete(h.sessions, id)
	}
	h.activeRelays.Store(0)
	h.waitingPeers.Store(0)
	h.mu.Unlock()

	for ws := range sockets {
		_ = ws.Close()
	}
}

func (h *Hub) Metrics() (bytesForwarded, rejectedConns uint64) {
	for i := range h.bytesForwarded {
		bytesForwarded += h.bytesForwarded[i].n.Load()
	}
	return bytesForwarded, h.rejectedConns.Load() + h.limiter.Rejected()
}

func (h *Hub) Stats() (activeRelays int, waitingPeers int) {
	return int(h.activeRelays.Load()), int(h.waitingPeers.Load())
}

func (h *Hub) ServeHTTP(w http.ResponseWriter, r *http.Request) {
	if h.closing.Load() {
		http.Error(w, "relay shutting down", http.StatusServiceUnavailable)
		return
	}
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
	if !h.trackLiveConn(ws) {
		_ = ws.Close()
		return
	}
	defer h.untrackLiveConn(ws)

	ws.SetReadLimit(maxPreAuthPacket)
	h.handleConn(ws)
}

func (h *Hub) trackLiveConn(ws *websocket.Conn) bool {
	h.mu.Lock()
	defer h.mu.Unlock()
	if h.closed {
		return false
	}
	h.liveConns[ws] = struct{}{}
	return true
}

func (h *Hub) untrackLiveConn(ws *websocket.Conn) {
	h.mu.Lock()
	delete(h.liveConns, ws)
	h.mu.Unlock()
}
