package domain

import (
	"crypto/ed25519"
	"testing"
	"time"
)

func TestSignedRelayVoucherLifecycle(t *testing.T) {
	seed := make([]byte, ed25519.SeedSize)
	for i := range seed {
		seed[i] = byte(i + 10)
	}
	priv := ed25519.NewKeyFromSeed(seed)
	pub := priv.Public().(ed25519.PublicKey)

	now := time.UnixMilli(1_765_800_000_000)
	claims := VoucherClaims{
		TokenID:     "tok-123",
		SessionID:   "sess-1",
		DeviceID:    "ctrl-01",
		Role:        RoleController,
		ExpiresAtMs: now.Add(30 * time.Second).UnixMilli(),
	}
	token, err := SignRelayVoucher(priv, claims)
	if err != nil {
		t.Fatalf("sign voucher: %v", err)
	}

	got, err := VerifyRelayVoucher(pub, token, "sess-1", "ctrl-01", RoleController, now)
	if err != nil {
		t.Fatalf("verify valid voucher: %v", err)
	}
	if got.TokenID != "tok-123" {
		t.Fatalf("unexpected token id: %s", got.TokenID)
	}

	// Tampered token rejected
	tampered := token[:len(token)-2] + "AA"
	if _, err := VerifyRelayVoucher(pub, tampered, "sess-1", "ctrl-01", RoleController, now); err != ErrInvalidVoucher {
		t.Fatalf("expected ErrInvalidVoucher, got %v", err)
	}

	// Mismatched session/device/role rejected
	if _, err := VerifyRelayVoucher(pub, token, "sess-other", "ctrl-01", RoleController, now); err != ErrVoucherMismatch {
		t.Fatalf("expected ErrVoucherMismatch for session, got %v", err)
	}
	if _, err := VerifyRelayVoucher(pub, token, "sess-1", "other-dev", RoleController, now); err != ErrVoucherMismatch {
		t.Fatalf("expected ErrVoucherMismatch for device, got %v", err)
	}
	if _, err := VerifyRelayVoucher(pub, token, "sess-1", "ctrl-01", RoleHost, now); err != ErrVoucherMismatch {
		t.Fatalf("expected ErrVoucherMismatch for role, got %v", err)
	}

	// Expired voucher rejected
	if _, err := VerifyRelayVoucher(pub, token, "sess-1", "ctrl-01", RoleController, now.Add(time.Minute)); err != ErrVoucherExpired {
		t.Fatalf("expected ErrVoucherExpired, got %v", err)
	}
}
