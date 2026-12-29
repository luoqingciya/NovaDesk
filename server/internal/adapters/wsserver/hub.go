package wsserver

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
	"github.com/luoqingciya/NovaDesk/server/internal/application"
	"github.com/luoqingciya/NovaDesk/server/internal/protocol"
	protocolv1 "github.com/luoqingciya/NovaDesk/server/internal/protocol/v1"
)

const (
	writeTimeout        = 5 * time.Second
	sweeperWriteTimeout = 1 * time.Second
	preRegisterTimeout  = 10 * time.Second
	maxCallTTL          = 60 * time.Second
	maxMessageSize      = 64 * 1024

	deviceLockShards  = 64
	asyncWorkerCount  = 16
	asyncQueueBacklog = 2048
)

type asyncDelivery struct {
	conn    *clientConn
	raw     []byte
	timeout time.Duration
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
	closing       atomic.Bool

	// Striped per-device locks serialize lease changes with connection map updates
	// without globally serializing unrelated devices. Zero-value safe for unit tests.
	deviceLocks [deviceLockShards]sync.Mutex

	mu        sync.RWMutex
	closed    bool
	conns     map[string]*clientConn
	liveConns map[*clientConn]struct{}

	stopOnce  sync.Once
	stopCh    chan struct{}
	asyncOnce sync.Once
	asyncCh   chan asyncDelivery

	upgrader websocket.Upgrader
}

func NewHub(svc *application.SignalService, version string, logger *slog.Logger) *Hub {
	if logger == nil {
		logger = slog.Default()
	}
	return &Hub{
		svc:       svc,
		version:   version,
		logger:    logger,
		conns:     make(map[string]*clientConn),
		liveConns: make(map[*clientConn]struct{}),
		stopCh:    make(chan struct{}),
		upgrader: websocket.Upgrader{
			Subprotocols: []string{protocol.PresenceProtocol},
			// Reuse net/http's hijacked bufio.Reader and pool write buffers across
			// high-fanout, mostly-idle signaling and presence sockets.
			ReadBufferSize:  0,
			WriteBufferSize: 4096,
			WriteBufferPool: &sync.Pool{},
			CheckOrigin:     func(_ *http.Request) bool { return true },
		},
	}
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
					raw, encErr := protocol.AppendTrustedEnvelope(nil, endEnv)
					if encErr != nil {
						continue
					}
					h.sendRawAsync(rec.CallerID, raw, sweeperWriteTimeout)
					h.sendRawAsync(rec.CalleeID, raw, sweeperWriteTimeout)
				}
			}
		}
	}()
}

func (h *Hub) ServeHTTP(w http.ResponseWriter, r *http.Request) {
	if h.closing.Load() {
		http.Error(w, "signal hub shutting down", http.StatusServiceUnavailable)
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
	ws.SetReadLimit(maxMessageSize)
	conn := &clientConn{ws: ws, presence: ws.Subprotocol() == protocol.PresenceProtocol}
	if !h.trackLiveConn(conn) {
		_ = ws.Close()
		return
	}
	defer h.untrackLiveConn(conn)

	h.handleConnection(r.Context(), conn)
}

func (h *Hub) deviceLock(deviceID string) *sync.Mutex {
	var sum uint32 = 2166136261
	for i := 0; i < len(deviceID); i++ {
		sum ^= uint32(deviceID[i])
		sum *= 16777619
	}
	return &h.deviceLocks[sum&(deviceLockShards-1)]
}

func (h *Hub) trackLiveConn(conn *clientConn) bool {
	h.mu.Lock()
	defer h.mu.Unlock()
	if h.closed {
		return false
	}
	if h.liveConns == nil {
		h.liveConns = make(map[*clientConn]struct{})
	}
	h.liveConns[conn] = struct{}{}
	return true
}

func (h *Hub) untrackLiveConn(conn *clientConn) {
	h.mu.Lock()
	delete(h.liveConns, conn)
	h.mu.Unlock()
}

// setConn binds deviceID to conn under h.mu and returns any evicted previous connection
// so the caller can close its socket outside locks.
func (h *Hub) setConn(deviceID string, conn *clientConn) (prev *clientConn, ok bool) {
	h.mu.Lock()
	defer h.mu.Unlock()
	if h.closed {
		return nil, false
	}
	prev = h.conns[deviceID]
	if prev != nil && prev != conn {
		prev.evicted.Store(true)
	}
	h.conns[deviceID] = conn
	return prev, true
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
	c := h.conns[deviceID]
	h.mu.RUnlock()
	return c
}

func (h *Hub) sendToDevice(deviceID string, env *protocolv1.Envelope) bool {
	conn := h.connection(deviceID)
	if conn == nil {
		return false
	}
	return conn.sendEnvelope(env) == nil
}

func (h *Hub) ensureAsyncPool() {
	h.asyncOnce.Do(func() {
		h.asyncCh = make(chan asyncDelivery, asyncQueueBacklog)
		stopCh := h.stopCh
		for i := 0; i < asyncWorkerCount; i++ {
			go func() {
				for {
					select {
					case <-stopCh:
						return
					case task := <-h.asyncCh:
						_ = task.conn.sendRawWithTimeout(task.raw, task.timeout)
					}
				}
			}()
		}
	})
}

// sendRawAsync delivers pre-encoded envelopes via a bounded worker pool so stalled
// peers cannot freeze the pending-session sweeper or hold disconnect IP limiter slots.
func (h *Hub) sendRawAsync(deviceID string, raw []byte, timeout time.Duration) {
	if h.closing.Load() {
		return
	}
	conn := h.connection(deviceID)
	if conn == nil {
		return
	}
	h.ensureAsyncPool()
	select {
	case h.asyncCh <- asyncDelivery{conn: conn, raw: raw, timeout: timeout}:
	default:
		if h.logger != nil {
			h.logger.Warn("async notification queue saturated; dropping frame", "device_id", deviceID)
		}
	}
}

// CloseAll closes all active and pre-register signaling WebSockets during graceful shutdown.
func (h *Hub) CloseAll() {
	h.closing.Store(true)
	if h.stopCh != nil {
		h.stopOnce.Do(func() {
			close(h.stopCh)
		})
	}
	h.mu.Lock()
	h.closed = true
	sockets := make(map[*websocket.Conn]struct{}, len(h.liveConns)+len(h.conns))
	for c := range h.liveConns {
		if c != nil && c.ws != nil {
			sockets[c.ws] = struct{}{}
		}
	}
	clear(h.liveConns)
	for _, c := range h.conns {
		if c != nil && c.ws != nil {
			sockets[c.ws] = struct{}{}
		}
	}
	h.mu.Unlock()

	for ws := range sockets {
		_ = ws.Close()
	}
}
