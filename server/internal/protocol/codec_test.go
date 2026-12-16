package protocol

import (
	"os"
	"path/filepath"
	"testing"

	protocolv1 "github.com/luoqingciya/NovaDesk/server/internal/protocol/v1"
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

func TestCandidateOfferSupportsIPv6UdpAndReflexive(t *testing.T) {
	valid := &protocolv1.Envelope{
		ProtocolVersion: ProtocolVersionV1,
		MessageId:       "msg-cand-v6-udp",
		TimestampMs:     1765800073000,
		Payload: &protocolv1.Envelope_CandidateOffer{
			CandidateOffer: &protocolv1.CandidateOffer{
				SessionId:      "sess-v6-udp",
				SenderDeviceId: "ctrl-01",
				Candidates: []*protocolv1.DirectCandidate{
					{
						Ip:        "2001:db8::42",
						Port:      45123,
						Transport: "udp",
						Kind:      protocolv1.CandidateKind_CANDIDATE_KIND_REFLEXIVE,
						Priority:  130,
					},
					{
						Ip:        "2001:db8::42",
						Port:      45124,
						Transport: "tcp",
						Kind:      protocolv1.CandidateKind_CANDIDATE_KIND_HOST,
						Priority:  140,
					},
				},
				DirectTimeoutMs: 2500,
			},
		},
	}
	raw, err := EncodeEnvelope(valid)
	if err != nil {
		t.Fatalf("expected IPv6/UDP candidate offer to encode, got error: %v", err)
	}
	decoded, err := DecodeAndValidateEnvelope(raw)
	if err != nil {
		t.Fatalf("expected IPv6/UDP candidate offer to decode, got error: %v", err)
	}
	if !proto.Equal(valid, decoded) {
		t.Fatalf("round-trip mismatch for IPv6/UDP candidate offer")
	}

	invalidTransport := proto.Clone(valid).(*protocolv1.Envelope)
	invalidTransport.GetCandidateOffer().Candidates[0].Transport = "sctp"
	if _, err := EncodeEnvelope(invalidTransport); err == nil {
		t.Fatal("expected unsupported transport 'sctp' to fail validation")
	}
}
