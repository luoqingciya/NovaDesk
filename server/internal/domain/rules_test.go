package domain

import (
	"crypto/ed25519"
	"testing"
	"time"
)

func TestDeviceLeaseAndHostCapabilities(t *testing.T) {
	now := time.Now()
	android := DeviceLease{
		DeviceID: "android-ctrl-01",
		Capabilities: DeviceCapabilities{
			CanControl: true,
			CanHost:    true, // even if misreported, android cannot host
			Platform:   "android",
		},
		ExpiresAt: now.Add(time.Minute),
	}
	if android.CanHost() {
		t.Fatal("android lease must not be allowed to host")
	}

	linux := DeviceLease{
		DeviceID: "linux-host-01",
		Capabilities: DeviceCapabilities{
			CanControl: true,
			CanHost:    true,
			Platform:   "linux",
		},
		ExpiresAt: now.Add(time.Minute),
	}
	if !linux.CanHost() || !linux.IsActive(now) {
		t.Fatal("expected active linux host lease")
	}
}

func TestVerifyRegisterProof(t *testing.T) {
	seed := make([]byte, ed25519.SeedSize)
	for i := range seed {
		seed[i] = byte(i + 1)
	}
	priv := ed25519.NewKeyFromSeed(seed)
	pub := priv.Public().(ed25519.PublicKey)
	sig := ed25519.Sign(priv, RegisterTranscript("linux-host-01", "nonce-1"))

	if err := VerifyRegisterProof(pub, sig, "linux-host-01", "nonce-1"); err != nil {
		t.Fatalf("expected valid proof, got %v", err)
	}
	if err := VerifyRegisterProof(pub, sig, "linux-host-01", "wrong-nonce"); err != ErrInvalidSignature {
		t.Fatalf("expected ErrInvalidSignature for wrong nonce, got %v", err)
	}
	if err := VerifyRegisterProof([]byte{1, 2, 3}, sig, "linux-host-01", "nonce-1"); err != ErrInvalidSignature {
		t.Fatalf("expected ErrInvalidSignature for short key, got %v", err)
	}
}

func TestSessionRecordScopeRules(t *testing.T) {
	now := time.Now()
	s := SessionRecord{
		SessionID:      "sess-1",
		CallerID:       "ctrl-1",
		CalleeID:       "host-1",
		RequestedScope: ScopeViewOnly,
		Status:         StatusPending,
		ExpiresAt:      now.Add(30 * time.Second),
	}
	if err := s.ApplyDecision(DecisionAcceptControl, ScopeControl, now); err != ErrScopeEscalation {
		t.Fatalf("expected ErrScopeEscalation, got %v", err)
	}
	if err := s.ApplyDecision(DecisionAcceptViewOnly, ScopeViewOnly, now); err != nil {
		t.Fatalf("unexpected error: %v", err)
	}
	if s.Status != StatusActive || s.GrantedScope != ScopeViewOnly {
		t.Fatalf("unexpected session state: %+v", s)
	}
}

func TestRelayVoucherSingleUseAndBinding(t *testing.T) {
	now := time.Now()
	v := RelayVoucher{
		Token:     "tok-1",
		SessionID: "sess-1",
		DeviceID:  "ctrl-1",
		Role:      RoleController,
		ExpiresAt: now.Add(time.Minute),
	}
	if err := v.Redeem("sess-1", "other-1", RoleController, now); err != ErrVoucherMismatch {
		t.Fatalf("expected ErrVoucherMismatch, got %v", err)
	}
	if err := v.Redeem("sess-1", "ctrl-1", RoleController, now); err != nil {
		t.Fatalf("unexpected redeem error: %v", err)
	}
	if err := v.Redeem("sess-1", "ctrl-1", RoleController, now); err != ErrVoucherUsed {
		t.Fatalf("expected ErrVoucherUsed on replay, got %v", err)
	}
}
