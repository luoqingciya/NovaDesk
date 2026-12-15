package protocol

import (
	"os"
	"path/filepath"
	"testing"

	"google.golang.org/protobuf/proto"
)

func TestCanonicalSamplesRoundTrip(t *testing.T) {
	for name, env := range CanonicalValidSamples() {
		raw, err := EncodeEnvelope(env)
		if err != nil {
			t.Fatalf("encode %s: %v", name, err)
		}
		decoded, err := DecodeAndValidateEnvelope(raw)
		if err != nil {
			t.Fatalf("decode %s: %v", name, err)
		}
		if !proto.Equal(env, decoded) {
			t.Fatalf("round-trip mismatch for %s", name)
		}
	}
}

func TestCheckedInFixtures(t *testing.T) {
	fixturesDir := filepath.Join("..", "..", "..", "protocol", "fixtures")
	validFiles, err := filepath.Glob(filepath.Join(fixturesDir, "valid", "*.pb"))
	if err != nil {
		t.Fatalf("glob valid: %v", err)
	}
	if len(validFiles) == 0 {
		t.Fatal("expected valid fixtures in protocol/fixtures/valid")
	}
	for _, f := range validFiles {
		raw, err := os.ReadFile(f)
		if err != nil {
			t.Fatalf("read %s: %v", f, err)
		}
		if _, err := DecodeAndValidateEnvelope(raw); err != nil {
			t.Fatalf("valid fixture %s failed: %v", f, err)
		}
	}

	invalidFiles, err := filepath.Glob(filepath.Join(fixturesDir, "invalid", "*.pb"))
	if err != nil {
		t.Fatalf("glob invalid: %v", err)
	}
	if len(invalidFiles) == 0 {
		t.Fatal("expected invalid fixtures in protocol/fixtures/invalid")
	}
	for _, f := range invalidFiles {
		raw, err := os.ReadFile(f)
		if err != nil {
			t.Fatalf("read %s: %v", f, err)
		}
		if _, err := DecodeAndValidateEnvelope(raw); err == nil {
			t.Fatalf("invalid fixture %s unexpectedly passed", f)
		}
	}
}
