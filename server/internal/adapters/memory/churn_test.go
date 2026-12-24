package memory

import (
	"context"
	"strconv"
	"testing"
	"time"

	"github.com/luoqingciya/NovaDesk/server/internal/domain"
)

func fillEnded(t testing.TB, store *Store, count int) {
	t.Helper()
	ctx := context.Background()
	for i := 0; i < count; i++ {
		rec := domain.SessionRecord{SessionID: strconv.Itoa(i), CallerID: "123456789", CalleeID: "987654321", Status: domain.StatusPending}
		if err := store.CreateSession(ctx, rec); err != nil {
			t.Fatal(err)
		}
		rec.Status = domain.StatusEnded
		if err := store.UpdateSession(ctx, rec); err != nil {
			t.Fatal(err)
		}
	}
}

func BenchmarkSweepAfterChurn(b *testing.B) {
	store := NewStore()
	fillEnded(b, store, 100000)
	now := time.Now()
	ctx := context.Background()
	if err := store.CreateSession(ctx, domain.SessionRecord{SessionID: "pending", Status: domain.StatusPending, ExpiresAt: now.Add(time.Hour)}); err != nil {
		b.Fatal(err)
	}
	b.ResetTimer()
	for i := 0; i < b.N; i++ {
		if expired, err := store.ExpirePendingSessions(ctx, now); err != nil || len(expired) != 0 {
			b.Fatal("unexpected expiry")
		}
	}
}

func TestSessionChurnPreservesIDsAndBoundsHistory(t *testing.T) {
	ctx := context.Background()
	store := NewStore()
	const count = 100000
	fillEnded(t, store, count)
	if len(store.sessions) != 0 || len(store.recentEnded) != maxRecentEnded || len(store.retiredIDs) != count-maxRecentEnded {
		t.Fatal("unexpected history size")
	}
	for _, id := range []string{"0", "50000", "99999"} {
		if err := store.CreateSession(ctx, domain.SessionRecord{SessionID: id}); err != domain.ErrDuplicateSession {
			t.Fatalf("ID %s reused: %v", id, err)
		}
	}
	if _, ok, _ := store.GetSession(ctx, "0"); ok {
		t.Fatal("old details retained")
	}
	rec, ok, _ := store.GetSession(ctx, "99999")
	if !ok || rec.Status != domain.StatusEnded || rec.CalleeID != "987654321" {
		t.Fatal("missing recent details")
	}
	rec.Status = domain.StatusActive
	if err := store.UpdateSession(ctx, rec); err != domain.ErrSessionExpired {
		t.Fatalf("late activation: %v", err)
	}
}

func TestTimeoutAndDisconnectLeaveLiveSet(t *testing.T) {
	ctx := context.Background()
	store := NewStore()
	now := time.Now()
	for _, rec := range []domain.SessionRecord{
		{SessionID: "timeout", CallerID: "first", Status: domain.StatusPending, ExpiresAt: now},
		{SessionID: "disconnect", CalleeID: "first", Status: domain.StatusActive},
		{SessionID: "unrelated", CalleeID: "other", Status: domain.StatusActive},
	} {
		if err := store.CreateSession(ctx, rec); err != nil {
			t.Fatal(err)
		}
	}
	expired, err := store.ExpirePendingSessions(ctx, now)
	if err != nil || len(expired) != 1 || expired[0].Status != domain.StatusEnded || expired[0].SessionID != "timeout" {
		t.Fatal(expired, err)
	}
	ended, err := store.EndSessionsForDevice(ctx, "first")
	if err != nil || len(ended) != 1 || ended[0].Status != domain.StatusEnded || ended[0].SessionID != "disconnect" {
		t.Fatal(ended, err)
	}
	if len(store.sessions) != 1 || len(store.recentEnded) != 2 {
		t.Fatal("wrong live set")
	}
	if n, _ := store.CountActiveSessions(ctx); n != 1 {
		t.Fatal(n)
	}
}

func TestStoreBoundsRetiredIDsAndCleansExpiredVouchers(t *testing.T) {
	ctx := context.Background()
	store := NewStoreWithMaxRetired(8)
	fillEnded(t, store, maxRecentEnded+20)
	if got := store.RetiredSessionCount(); got != 8 {
		t.Fatalf("expected retiredIDs bounded to 8, got %d", got)
	}
	now := time.Now()
	_ = store.SaveVoucher(ctx, domain.RelayVoucher{
		Token:     "expired-tok",
		ExpiresAt: now.Add(-time.Second),
	})
	_ = store.SaveVoucher(ctx, domain.RelayVoucher{
		Token:     "redeemed-tok",
		ExpiresAt: now.Add(time.Minute),
		Redeemed:  true,
	})
	_ = store.SaveVoucher(ctx, domain.RelayVoucher{
		Token:     "live-tok",
		ExpiresAt: now.Add(time.Minute),
	})
	_, _ = store.MarkMessageSeen(ctx, "dev1", "msg1", now.Add(-time.Minute), time.Second)
	removedVouchers, removedDedup := store.CleanupExpired(ctx, now)
	if removedVouchers != 2 || removedDedup != 1 {
		t.Fatalf("expected 2 vouchers and 1 dedup cleaned, got %d and %d", removedVouchers, removedDedup)
	}
	if pending, _ := store.CountPendingVouchers(ctx, now); pending != 1 {
		t.Fatalf("expected 1 live voucher remaining, got %d", pending)
	}
}
