package memory

import (
	"context"
	"strconv"
	"testing"
	"time"

	"github.com/luoqingciya/NovaDesk/server/internal/domain"
)

func TestDedupRingEvictionAndDuplicateDetection(t *testing.T) {
	ctx := context.Background()
	store := NewStore()
	now := time.Now()
	for i := 0; i < maxDedupEntriesPerDevice+64; i++ {
		id := "m-" + strconv.Itoa(i)
		seen, err := store.MarkMessageSeen(ctx, "dev-ring", id, now, time.Minute)
		if err != nil || seen {
			t.Fatalf("i=%d expected unseen, got seen=%v err=%v", i, seen, err)
		}
	}
	// Latest message must be detected as duplicate; evicted oldest must not.
	latest := "m-" + strconv.Itoa(maxDedupEntriesPerDevice+63)
	if seen, _ := store.MarkMessageSeen(ctx, "dev-ring", latest, now, time.Minute); !seen {
		t.Fatal("expected latest message to be detected as duplicate")
	}
	if seen, _ := store.MarkMessageSeen(ctx, "dev-ring", "m-0", now, time.Minute); seen {
		t.Fatal("expected oldest evicted message to be accepted again")
	}
}

func BenchmarkMarkMessageSeen(b *testing.B) {
	ctx := context.Background()
	store := NewStore()
	now := time.Now()
	ids := make([]string, 2048)
	for i := range ids {
		ids[i] = "msg-" + strconv.Itoa(i)
	}
	b.ReportAllocs()
	b.ResetTimer()
	for i := 0; i < b.N; i++ {
		_, _ = store.MarkMessageSeen(ctx, "dev-bench", ids[i&2047], now, 5*time.Minute)
	}
}

func BenchmarkEndSessionsForDeviceWith10kActive(b *testing.B) {
	ctx := context.Background()
	store := NewStore()
	now := time.Now()
	for i := 0; i < 10000; i++ {
		id := "s-" + strconv.Itoa(i)
		_ = store.CreateSession(ctx, domain.SessionRecord{
			SessionID: id,
			CallerID:  "caller-" + strconv.Itoa(i),
			CalleeID:  "callee-" + strconv.Itoa(i),
			Status:    domain.StatusActive,
			ExpiresAt: now.Add(time.Hour),
		})
	}
	b.ReportAllocs()
	b.ResetTimer()
	for i := 0; i < b.N; i++ {
		sid := "churn-" + strconv.Itoa(i)
		_ = store.CreateSession(ctx, domain.SessionRecord{
			SessionID: sid,
			CallerID:  "hot-caller",
			CalleeID:  "hot-callee",
			Status:    domain.StatusActive,
			ExpiresAt: now.Add(time.Hour),
		})
		ended, err := store.EndSessionsForDevice(ctx, "hot-caller")
		if err != nil || len(ended) != 1 {
			b.Fatalf("expected 1 ended session, got %d err=%v", len(ended), err)
		}
	}
}
