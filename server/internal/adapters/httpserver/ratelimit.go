package httpserver

import (
	"net"
	"net/http"
	"net/netip"
	"strings"
	"sync"
	"sync/atomic"
	"time"
)

const (
	maxIPBuckets           = 16384
	emergencySweepCooldown = time.Second
)

type ipBucket struct {
	active     int
	tokens     float64
	lastRefill time.Time
}

// IPLimiter enforces optional per-IP concurrent connection caps and connection rate limits.
type IPLimiter struct {
	maxConns       int
	ratePerSec     float64
	burst          float64
	now            func() time.Time
	trustedProxies []netip.Prefix

	mu                 sync.Mutex
	buckets            map[string]*ipBucket
	lastSweep          time.Time
	lastEmergencySweep time.Time
	rejected           atomic.Uint64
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

// WithTrustedProxies configures CIDR ranges or single IPs whose X-Forwarded-For headers are trusted.
func (l *IPLimiter) WithTrustedProxies(entries []string) *IPLimiter {
	if l == nil {
		return nil
	}
	var parsed []netip.Prefix
	for _, raw := range entries {
		s := strings.TrimSpace(raw)
		if s == "" {
			continue
		}
		if prefix, err := netip.ParsePrefix(s); err == nil {
			parsed = append(parsed, prefix.Masked())
			continue
		}
		if addr, err := netip.ParseAddr(s); err == nil && addr.Zone() == "" {
			addr = addr.Unmap()
			parsed = append(parsed, netip.PrefixFrom(addr, addr.BitLen()))
		}
	}
	l.trustedProxies = parsed
	return l
}

func (l *IPLimiter) isTrustedProxyAddr(addr netip.Addr) bool {
	if l == nil || len(l.trustedProxies) == 0 || !addr.IsValid() {
		return false
	}
	unmapped := addr.Unmap()
	for _, prefix := range l.trustedProxies {
		if prefix.Contains(addr) || prefix.Contains(unmapped) {
			return true
		}
	}
	return false
}

// normalizeClientAddr collapses IPv6 addresses to their /64 prefix so a single IPv6
// subscriber cannot bypass rate limits or exhaust memory by rotating interface IDs.
func normalizeClientAddr(addr netip.Addr) string {
	a := addr.Unmap()
	if a.Is4() {
		return a.String()
	}
	return netip.PrefixFrom(a, 64).Masked().String()
}

// ClientIP extracts the remote IP without port from r.RemoteAddr.
func ClientIP(r *http.Request) string {
	if r == nil {
		return ""
	}
	raw := strings.TrimSpace(r.RemoteAddr)
	if host, _, err := net.SplitHostPort(raw); err == nil && host != "" {
		return host
	}
	return raw
}

func (l *IPLimiter) clientKey(r *http.Request) string {
	remote := ClientIP(r)
	if remote == "" {
		return ""
	}
	remoteAddr, err := netip.ParseAddr(remote)
	if err != nil || remoteAddr.Zone() != "" {
		return remote
	}
	if l.isTrustedProxyAddr(remoteAddr) {
		if xff := r.Header.Get("X-Forwarded-For"); xff != "" {
			rem := xff
			for {
				idx := strings.LastIndexByte(rem, ',')
				var seg string
				if idx >= 0 {
					seg = rem[idx+1:]
					rem = rem[:idx]
				} else {
					seg = rem
				}
				candidate := strings.TrimSpace(seg)
				if candidate != "" {
					if candAddr, candErr := netip.ParseAddr(candidate); candErr == nil && candAddr.Zone() == "" {
						if !l.isTrustedProxyAddr(candAddr) {
							return normalizeClientAddr(candAddr)
						}
					}
				}
				if idx < 0 {
					break
				}
			}
		}
	}
	return normalizeClientAddr(remoteAddr)
}

// Acquire checks rate and concurrency limits for the caller's IP.
// If ok is true, callers must invoke Release(ip) when the connection ends.
func (l *IPLimiter) Acquire(r *http.Request) (string, bool) {
	if l == nil || (l.maxConns <= 0 && l.ratePerSec <= 0) {
		return "", true
	}
	ip := l.clientKey(r)
	if ip == "" {
		return "", true
	}

	now := l.now()
	l.mu.Lock()
	defer l.mu.Unlock()

	if len(l.buckets) > 4096 && now.Sub(l.lastSweep) >= 30*time.Second {
		l.lastSweep = now
		for k, b := range l.buckets {
			if b.active <= 0 && now.Sub(b.lastRefill) > 2*time.Minute {
				delete(l.buckets, k)
			}
		}
	}

	b, ok := l.buckets[ip]
	if !ok {
		if len(l.buckets) >= maxIPBuckets {
			if l.lastEmergencySweep.IsZero() || now.Sub(l.lastEmergencySweep) >= emergencySweepCooldown {
				l.lastEmergencySweep = now
				for k, existing := range l.buckets {
					if existing.active <= 0 && now.Sub(existing.lastRefill) > 30*time.Second {
						delete(l.buckets, k)
					}
				}
			}
			if len(l.buckets) >= maxIPBuckets {
				l.rejected.Add(1)
				return "", false
			}
		}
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
		if trimmed == "" {
			continue
		}
		if trimmed == "*" {
			return func(_ *http.Request) bool { return true }
		}
		normalized = append(normalized, trimmed)
	}
	if len(normalized) == 0 {
		return func(_ *http.Request) bool { return true }
	}
	return func(r *http.Request) bool {
		origin := strings.TrimSpace(r.Header.Get("Origin"))
		if origin == "" {
			return true
		}
		for _, candidate := range normalized {
			if strings.EqualFold(origin, candidate) {
				return true
			}
		}
		return false
	}
}
