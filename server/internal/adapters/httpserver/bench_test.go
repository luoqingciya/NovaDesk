package httpserver

import (
	"net/http"
	"net/http/httptest"
	"strconv"
	"testing"
)

func BenchmarkIPLimiterAcquireRelease(b *testing.B) {
	limiter := NewIPLimiter(100, 1e12).WithTrustedProxies([]string{"10.0.0.0/8"})
	req := httptest.NewRequest(http.MethodGet, "/ws/v1", nil)
	req.RemoteAddr = "10.1.2.3:45678"
	req.Header.Set("X-Forwarded-For", "2001:db8:abcd:1234::99, 10.1.2.3")

	b.ReportAllocs()
	b.ResetTimer()
	for i := 0; i < b.N; i++ {
		ip, ok := limiter.Acquire(req)
		if !ok {
			b.Fatal("unexpected rate limit")
		}
		limiter.Release(ip)
	}
}

func BenchmarkIPLimiterFlood16kIPs(b *testing.B) {
	limiter := NewIPLimiter(10, 10)
	reqs := make([]*http.Request, maxIPBuckets+64)
	for i := range reqs {
		r := httptest.NewRequest(http.MethodGet, "/ws/v1", nil)
		r.RemoteAddr = "198.51." + strconv.Itoa((i>>8)&255) + "." + strconv.Itoa(i&255) + ":1234"
		reqs[i] = r
	}
	// Saturate table with active buckets.
	for i := 0; i < maxIPBuckets; i++ {
		_, _ = limiter.Acquire(reqs[i])
	}

	b.ReportAllocs()
	b.ResetTimer()
	for i := 0; i < b.N; i++ {
		_, _ = limiter.Acquire(reqs[maxIPBuckets+(i&63)])
	}
}
