package httpserver

import (
	"net"
	"net/http"
	"strings"
	"sync"
	"sync/atomic"
	"time"
)

type ipBucket struct {
	active     int
	tokens     float64
	lastRefill time.Time
}

// IPLimiter enforces optional per-IP concurrent connection caps and connection rate limits.
type IPLimiter struct {
	maxConns   int
	ratePerSec float64
	burst      float64
	now        func() time.Time

	mu       sync.Mutex
	buckets  map[string]*ipBucket
	rejected atomic.Uint64
}

// NewIPLimiter creates a per-IP connection/rate limiter. Zero or negative values disable each limit.
func NewIPLimiter(maxConns int, ratePerSec float64) *IPLimiter {
	burst := ratePerSec * 2
	if burst < 10 && ratePerSec > 0 {
		burst = 10
	}
	return &IPLimiter{
		maxConns:   maxConns,
		ratePerSec: ratePerSec,
		burst:      burst,
		now:        time.Now,
		buckets:    make(map[string]*ipBucket),
	}
}

// ClientIP extracts the remote IP without port from r.RemoteAddr.
func ClientIP(r *http.Request) string {
	if r == nil {
		return ""
	}
	host, _, err := net.SplitHostPort(strings.TrimSpace(r.RemoteAddr))
	if err == nil && host != "" {
		return host
	}
	return strings.TrimSpace(r.RemoteAddr)
}

// Acquire checks rate and concurrency limits for the caller's IP.
// If ok is true, callers must invoke Release(ip) when the connection ends.
func (l *IPLimiter) Acquire(r *http.Request) (string, bool) {
	if l == nil || (l.maxConns <= 0 && l.ratePerSec <= 0) {
		return "", true
	}
	ip := ClientIP(r)
	if ip == "" {
		return "", true
	}

	now := l.now()
	l.mu.Lock()
	defer l.mu.Unlock()

	if len(l.buckets) > 4096 {
		for k, b := range l.buckets {
			if b.active <= 0 && now.Sub(b.lastRefill) > 2*time.Minute {
				delete(l.buckets, k)
			}
		}
	}

	b, ok := l.buckets[ip]
	if !ok {
		b = &ipBucket{
			tokens:     l.burst,
			lastRefill: now,
		}
		l.buckets[ip] = b
	}

	if l.ratePerSec > 0 {
		elapsed := now.Sub(b.lastRefill).Seconds()
		if elapsed > 0 {
			b.tokens += elapsed * l.ratePerSec
			if b.tokens > l.burst {
				b.tokens = l.burst
			}
			b.lastRefill = now
		}
		if b.tokens < 1.0 {
			l.rejected.Add(1)
			return "", false
		}
	}

	if l.maxConns > 0 && b.active >= l.maxConns {
		l.rejected.Add(1)
		return "", false
	}

	if l.ratePerSec > 0 {
		b.tokens -= 1.0
	}
	b.active++
	return ip, true
}

// Release decrements the active connection count for ip.
func (l *IPLimiter) Release(ip string) {
	if l == nil || ip == "" {
		return
	}
	l.mu.Lock()
	defer l.mu.Unlock()
	if b, ok := l.buckets[ip]; ok {
		b.active--
		if b.active <= 0 {
			b.active = 0
			if l.ratePerSec <= 0 {
				delete(l.buckets, ip)
			}
		}
	}
}

// Rejected returns the cumulative number of rejected upgrade attempts.
func (l *IPLimiter) Rejected() uint64 {
	if l == nil {
		return 0
	}
	return l.rejected.Load()
}

// OriginChecker builds a WebSocket CheckOrigin predicate.
// When allowed is empty, all origins are accepted. When configured, requests without
// an Origin header (native clients) or matching an allowed origin are accepted.
func OriginChecker(allowed []string) func(*http.Request) bool {
	var normalized []string
	for _, entry := range allowed {
		trimmed := strings.TrimSpace(entry)
		if trimmed != "" {
			normalized = append(normalized, strings.ToLower(trimmed))
		}
	}
	if len(normalized) == 0 {
		return func(_ *http.Request) bool { return true }
	}
	return func(r *http.Request) bool {
		origin := strings.TrimSpace(r.Header.Get("Origin"))
		if origin == "" {
			return true
		}
		lower := strings.ToLower(origin)
		for _, candidate := range normalized {
			if candidate == "*" || lower == candidate {
				return true
			}
		}
		return false
	}
}
