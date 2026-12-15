package application

import (
	"context"
	"crypto/ed25519"
	"fmt"
	"sync"
	"testing"
	"time"

	"github.com/luoqingciya/NovaDesk/server/internal/adapters/memory"
	"github.com/luoqingciya/NovaDesk/server/internal/domain"
)

func testKeyPair(seedByte byte) (ed25519.PublicKey, ed25519.PrivateKey) {
	seed := make([]byte, ed25519.SeedSize)
	for i := range seed {
		seed[i] = seedByte + byte(i)
	}
	priv := ed25519.NewKeyFromSeed(seed)
	return priv.Public().(ed25519.PublicKey), priv
}

func TestSignalServiceLifecycleAndConcurrency(t *testing.T) {
	ctx := context.Background()
	store := memory.NewStore()
	svc := NewSignalService(store, store, 30*time.Second)

	pk1, priv1 := testKeyPair(1)
	pk2, priv2 := testKeyPair(40)
	pk3, _ := testKeyPair(80)

	sig1 := ed25519.Sign(priv1, domain.RegisterTranscript("ctrl-01", "n1"))
	if _, err := svc.RegisterWithProof(ctx, "ctrl-01", pk1, sig1, "n1", domain.DeviceCapabilities{
		CanControl: true,
		CanHost:    false,
		Platform:   "android",
	}); err != nil {
		t.Fatalf("register ctrl: %v", err)
	}

	// Re-registering active device_id with a different key must fail
	sigMismatch := ed25519.Sign(priv2, domain.RegisterTranscript("ctrl-01", "n2"))
	if _, err := svc.RegisterWithProof(ctx, "ctrl-01", pk2, sigMismatch, "n2", domain.DeviceCapabilities{
		CanControl: true,
		CanHost:    false,
		Platform:   "android",
	}); err != domain.ErrDeviceKeyMismatch {
		t.Fatalf("expected ErrDeviceKeyMismatch, got %v", err)
	}

	sig2 := ed25519.Sign(priv2, domain.RegisterTranscript("host-01", "n3"))
	if _, err := svc.RegisterWithProof(ctx, "host-01", pk2, sig2, "n3", domain.DeviceCapabilities{
		CanControl: true,
		CanHost:    true,
		Platform:   "linux",
	}); err != nil {
		t.Fatalf("register host: %v", err)
	}

	// Cannot call android as host
	if _, err := svc.ForwardCall(ctx, "s-bad", "host-01", "ctrl-01", domain.ScopeViewOnly, 10*time.Second); err != domain.ErrHostingNotSupported {
		t.Fatalf("expected ErrHostingNotSupported, got %v", err)
	}

	// Valid call + wrong responder denied + valid responder accepted
	if _, err := svc.ForwardCall(ctx, "s-1", "ctrl-01", "host-01", domain.ScopeControl, 10*time.Second); err != nil {
		t.Fatalf("forward call: %v", err)
	}
	if _, err := svc.RespondCall(ctx, "s-1", "ctrl-01", domain.DecisionAcceptControl, domain.ScopeControl); err != domain.ErrUnauthorized {
		t.Fatalf("expected ErrUnauthorized when caller responds, got %v", err)
	}
	if _, err := svc.RespondCall(ctx, "s-1", "host-01", domain.DecisionAcceptViewOnly, domain.ScopeViewOnly); err != nil {
		t.Fatalf("respond call: %v", err)
	}

	// Duplicate message detection
	if err := svc.CheckDuplicateMessage(ctx, "ctrl-01", "msg-dup-1"); err != nil {
		t.Fatalf("first message check failed: %v", err)
	}
	if err := svc.CheckDuplicateMessage(ctx, "ctrl-01", "msg-dup-1"); err != domain.ErrDuplicateMessage {
		t.Fatalf("expected ErrDuplicateMessage, got %v", err)
	}

	// Concurrent heartbeats and stats to verify race safety under -race
	var wg sync.WaitGroup
	for i := 0; i < 16; i++ {
		wg.Add(1)
		go func(idx int) {
			defer wg.Done()
			id := fmt.Sprintf("peer-%02d", idx)
			_, _ = svc.Register(ctx, id, pk3, domain.DeviceCapabilities{CanControl: true, CanHost: true, Platform: "linux"})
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
