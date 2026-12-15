package config

import (
	"bytes"
	"crypto/ed25519"
	"path/filepath"
	"testing"
)

func TestWriteKeypairFilesAndReloadRoundTrip(t *testing.T) {
	dir := t.TempDir()
	signPath, verifyPath, fp, err := WriteKeypairFiles(dir)
	if err != nil {
		t.Fatalf("WriteKeypairFiles: %v", err)
	}
	if len(fp) != 19 {
		t.Fatalf("unexpected fingerprint format: %q", fp)
	}

	priv1, err := LoadOrCreateSigningKey("", signPath)
	if err != nil {
		t.Fatalf("load signing key 1: %v", err)
	}
	priv2, err := LoadOrCreateSigningKey("", signPath)
	if err != nil {
		t.Fatalf("load signing key 2: %v", err)
	}
	if !bytes.Equal(priv1, priv2) {
		t.Fatal("reloaded signing key differed across runs")
	}

	pub, err := LoadVerifyKey("", verifyPath)
	if err != nil {
		t.Fatalf("load verify key: %v", err)
	}
	derivedPub := priv1.Public().(ed25519.PublicKey)
	if !bytes.Equal(pub, derivedPub) {
		t.Fatal("verify key does not match signing key public component")
	}
	if got := KeyFingerprint(pub); got != fp {
		t.Fatalf("fingerprint mismatch: want %s, got %s", fp, got)
	}
}

func TestLoadOrCreateSigningKeyPersistsAcrossCalls(t *testing.T) {
	keyFile := filepath.Join(t.TempDir(), "nested", "signing.key")
	k1, err := LoadOrCreateSigningKey("", keyFile)
	if err != nil {
		t.Fatalf("first LoadOrCreateSigningKey: %v", err)
	}
	k2, err := LoadOrCreateSigningKey("", keyFile)
	if err != nil {
		t.Fatalf("second LoadOrCreateSigningKey: %v", err)
	}
	if !bytes.Equal(k1, k2) {
		t.Fatal("expected persisted key file to yield identical key across restarts")
	}
}

func TestLoadVerifyKeyErrors(t *testing.T) {
	if _, err := LoadVerifyKey("", ""); err == nil {
		t.Fatal("expected error when both hex and path are empty")
	}
	if _, err := LoadVerifyKey("abcd", ""); err == nil {
		t.Fatal("expected error on invalid pubkey length")
	}
	if KeyFingerprint(nil) != "" {
		t.Fatal("expected empty fingerprint for nil key")
	}
}
