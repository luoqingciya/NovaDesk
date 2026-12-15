package application

import (
	"context"
	"fmt"
	"sync"
	"testing"
	"time"

	"github.com/luoqingciya/NovaDesk/server/internal/adapters/memory"
	"github.com/luoqingciya/NovaDesk/server/internal/domain"
)

func TestSignalServiceLifecycleAndConcurrency(t *testing.T) {
	ctx := context.Background()
	store := memory.NewStore()
	svc := NewSignalService(store, store, 30*time.Second)

	_, err := svc.Register(ctx, "ctrl-01", []byte("pk1"), domain.DeviceCapabilities{
		CanControl: true,
		CanHost:    false,
		Platform:   "android",
	})
	if err != nil {
		t.Fatalf("register ctrl: %v", err)
	}
	_, err = svc.Register(ctx, "host-01", []byte("pk2"), domain.DeviceCapabilities{
		CanControl: true,
		CanHost:    true,
		Platform:   "linux",
	})
	if err != nil {
		t.Fatalf("register host: %v", err)
	}

	// Cannot call android as host
	if _, err := svc.ForwardCall(ctx, "s-bad", "host-01", "ctrl-01", domain.ScopeViewOnly, 10*time.Second); err != domain.ErrHostingNotSupported {
		t.Fatalf("expected ErrHostingNotSupported, got %v", err)
	}

	// Valid call
	if _, err := svc.ForwardCall(ctx, "s-1", "ctrl-01", "host-01", domain.ScopeControl, 10*time.Second); err != nil {
		t.Fatalf("forward call: %v", err)
	}
	if _, err := svc.RespondCall(ctx, "s-1", domain.DecisionAcceptViewOnly, domain.ScopeViewOnly); err != nil {
		t.Fatalf("respond call: %v", err)
	}

	// Concurrent heartbeats and stats to verify race safety under -race
	var wg sync.WaitGroup
	for i := 0; i < 16; i++ {
		wg.Add(1)
		go func(idx int) {
			defer wg.Done()
			id := fmt.Sprintf("peer-%02d", idx)
			_, _ = svc.Register(ctx, id, []byte("pk"), domain.DeviceCapabilities{CanControl: true, CanHost: true, Platform: "linux"})
			_, _ = svc.Heartbeat(ctx, id)
			_, _, _ = svc.Stats(ctx)
		}(i)
	}
	wg.Wait()
}

func TestRelayServiceVoucherConcurrency(t *testing.T) {
	ctx := context.Background()
	store := memory.NewStore()
	relay := NewRelayService(store)

	if _, err := relay.IssueVoucher(ctx, "tok-race", "sess-1", "ctrl-01", domain.RoleController, 10*time.Second); err != nil {
		t.Fatalf("issue voucher: %v", err)
	}

	var (
		wg        sync.WaitGroup
		successes int
		mu        sync.Mutex
	)
	for i := 0; i < 8; i++ {
		wg.Add(1)
		go func() {
			defer wg.Done()
			if err := relay.RedeemVoucher(ctx, "tok-race", "sess-1", "ctrl-01", domain.RoleController); err == nil {
				mu.Lock()
				successes++
				mu.Unlock()
			}
		}()
	}
	wg.Wait()
	if successes != 1 {
		t.Fatalf("expected exactly 1 successful redemption, got %d", successes)
	}
}
