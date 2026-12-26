package config

import (
	"crypto/ed25519"
	"crypto/rand"
	"crypto/sha256"
	"encoding/hex"
	"errors"
	"fmt"
	"log/slog"
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"time"
)

type Config struct {
	ListenAddr            string
	StunListenAddr        string
	TLSCertFile           string
	TLSKeyFile            string
	ShutdownTimeout       time.Duration
	LogLevel              string
	LeaseTTL              time.Duration
	CallSweepInterval     time.Duration
	RelayPublicURL        string
	VoucherTTL            time.Duration
	VoucherSigningKeyHex  string
	VoucherSigningKeyFile string
	VoucherVerifyKeyHex   string
	VoucherVerifyKeyFile  string
	PairWaitTimeout       time.Duration
	RelayMaxBytesPerSec   int64
	MaxConnsPerIP         int
	RateLimitPerSec       float64
	AllowedOrigins        []string
	TrustedProxies        []string
	Version               string
}

func LoadFromEnv(defaultAddr string) Config {
	return Config{
		ListenAddr:            envOrDefault("NOVADESK_LISTEN_ADDR", defaultAddr),
		StunListenAddr:        strings.TrimSpace(os.Getenv("NOVADESK_STUN_LISTEN_ADDR")),
		TLSCertFile:           strings.TrimSpace(os.Getenv("NOVADESK_TLS_CERT_FILE")),
		TLSKeyFile:            strings.TrimSpace(os.Getenv("NOVADESK_TLS_KEY_FILE")),
		ShutdownTimeout:       durationEnvOrDefault("NOVADESK_SHUTDOWN_TIMEOUT", 10*time.Second),
		LogLevel:              envOrDefault("NOVADESK_LOG_LEVEL", "info"),
		LeaseTTL:              durationEnvOrDefault("NOVADESK_LEASE_TTL", 60*time.Second),
		CallSweepInterval:     durationEnvOrDefault("NOVADESK_CALL_SWEEP_INTERVAL", 500*time.Millisecond),
		RelayPublicURL:        os.Getenv("NOVADESK_RELAY_PUBLIC_URL"),
		VoucherTTL:            durationEnvOrDefault("NOVADESK_VOUCHER_TTL", 30*time.Second),
		VoucherSigningKeyHex:  os.Getenv("NOVADESK_VOUCHER_SIGNING_KEY_HEX"),
		VoucherSigningKeyFile: os.Getenv("NOVADESK_VOUCHER_SIGNING_KEY_FILE"),
		VoucherVerifyKeyHex:   os.Getenv("NOVADESK_VOUCHER_VERIFY_KEY_HEX"),
		VoucherVerifyKeyFile:  os.Getenv("NOVADESK_VOUCHER_VERIFY_KEY_FILE"),
		PairWaitTimeout:       durationEnvOrDefault("NOVADESK_PAIR_WAIT_TIMEOUT", 15*time.Second),
		RelayMaxBytesPerSec:   int64EnvOrDefault("NOVADESK_RELAY_MAX_BYTES_PER_SEC", 20*1024*1024),
		MaxConnsPerIP:         intEnvOrDefault("NOVADESK_MAX_CONNS_PER_IP", 64),
		RateLimitPerSec:       float64EnvOrDefault("NOVADESK_RATE_LIMIT_PER_SEC", 30),
		AllowedOrigins:        csvEnv("NOVADESK_ALLOWED_ORIGINS"),
		TrustedProxies:        csvEnv("NOVADESK_TRUSTED_PROXIES"),
		Version:               envOrDefault("NOVADESK_VERSION", "0.1.0-Beta.6"),
	}
}

// ParseLogLevel maps NOVADESK_LOG_LEVEL strings to slog.Level (defaults to LevelInfo).
func ParseLogLevel(raw string) slog.Level {
	switch strings.ToLower(strings.TrimSpace(raw)) {
	case "debug":
		return slog.LevelDebug
	case "warn", "warning":
		return slog.LevelWarn
	case "error":
		return slog.LevelError
	default:
		return slog.LevelInfo
	}
}

// KeyFingerprint returns a compact SHA-256 fingerprint formatted as XXYY-XXYY-XXYY-XXYY.
func KeyFingerprint(pub ed25519.PublicKey) string {
	if len(pub) != ed25519.PublicKeySize {
		return ""
	}
	sum := sha256.Sum256(pub)
	return fmt.Sprintf("%02X%02X-%02X%02X-%02X%02X-%02X%02X",
		sum[0], sum[1], sum[2], sum[3], sum[4], sum[5], sum[6], sum[7])
}

// WriteKeypairFiles generates a fresh Ed25519 keypair and saves persistent signing & verify files.
func WriteKeypairFiles(dir string) (signingPath, verifyPath, fingerprint string, err error) {
	if strings.TrimSpace(dir) == "" {
		return "", "", "", errors.New("key directory must not be empty")
	}
	pub, priv, err := ed25519.GenerateKey(rand.Reader)
	if err != nil {
		return "", "", "", err
	}
	if err := os.MkdirAll(dir, 0o700); err != nil {
		return "", "", "", err
	}
	signingPath = filepath.Join(dir, "voucher_signing.key")
	verifyPath = filepath.Join(dir, "voucher_verify.pub")
	if err := os.WriteFile(signingPath, []byte(hex.EncodeToString(priv.Seed())+"\n"), 0o600); err != nil {
		return "", "", "", err
	}
	if err := os.WriteFile(verifyPath, []byte(hex.EncodeToString(pub)+"\n"), 0o644); err != nil {
		return "", "", "", err
	}
	return signingPath, verifyPath, KeyFingerprint(pub), nil
}

// LoadOrCreateSigningKey loads a 32-byte Ed25519 seed (hex) from env or file, or generates a fresh keypair
// only when the configured file does not yet exist. Non-ENOENT read errors fail fast instead of overwriting keys.
func LoadOrCreateSigningKey(hexVal, filePath string) (ed25519.PrivateKey, error) {
	if raw := strings.TrimSpace(hexVal); raw != "" {
		return parseSigningSeedHex(raw)
	}
	if filePath != "" {
		data, err := os.ReadFile(filePath)
		if err == nil {
			return parseSigningSeedHex(string(data))
		}
		if !errors.Is(err, os.ErrNotExist) {
			return nil, fmt.Errorf("read voucher signing key %s: %w", filePath, err)
		}
	}
	seed := make([]byte, ed25519.SeedSize)
	if _, err := rand.Read(seed); err != nil {
		return nil, err
	}
	if filePath != "" {
		if err := os.MkdirAll(filepath.Dir(filePath), 0o700); err != nil {
			return nil, err
		}
		if err := os.WriteFile(filePath, []byte(hex.EncodeToString(seed)+"\n"), 0o600); err != nil {
			return nil, err
		}
	}
	return ed25519.NewKeyFromSeed(seed), nil
}

// LoadVerifyKey loads a 32-byte Ed25519 public key (hex) from env or file for relay-side verification.
func LoadVerifyKey(hexVal, filePath string) (ed25519.PublicKey, error) {
	raw := strings.TrimSpace(hexVal)
	if raw == "" && filePath != "" {
		data, err := os.ReadFile(filePath)
		if err != nil {
			return nil, err
		}
		raw = strings.TrimSpace(string(data))
	}
	if raw == "" {
		return nil, errors.New("voucher verify public key not configured")
	}
	decoded, err := hex.DecodeString(raw)
	if err != nil || len(decoded) != ed25519.PublicKeySize {
		return nil, errors.New("invalid Ed25519 public key hex (expected 32 bytes)")
	}
	return ed25519.PublicKey(decoded), nil
}

func parseSigningSeedHex(raw string) (ed25519.PrivateKey, error) {
	decoded, err := hex.DecodeString(strings.TrimSpace(raw))
	if err != nil {
		return nil, err
	}
	switch len(decoded) {
	case ed25519.SeedSize:
		return ed25519.NewKeyFromSeed(decoded), nil
	case ed25519.PrivateKeySize:
		return ed25519.PrivateKey(decoded), nil
	default:
		return nil, errors.New("invalid Ed25519 signing key length")
	}
}

func envOrDefault(key, fallback string) string {
	if v := os.Getenv(key); v != "" {
		return v
	}
	return fallback
}

func durationEnvOrDefault(key string, fallback time.Duration) time.Duration {
	if v := os.Getenv(key); v != "" {
		if d, err := time.ParseDuration(v); err == nil && d > 0 {
			return d
		}
	}
	return fallback
}

func int64EnvOrDefault(key string, fallback int64) int64 {
	if v := os.Getenv(key); v != "" {
		if parsed, err := strconv.ParseInt(v, 10, 64); err == nil && parsed > 0 {
			return parsed
		}
	}
	return fallback
}

func intEnvOrDefault(key string, fallback int) int {
	if v := strings.TrimSpace(os.Getenv(key)); v != "" {
		if parsed, err := strconv.Atoi(v); err == nil && parsed >= 0 {
			return parsed
		}
	}
	return fallback
}

func float64EnvOrDefault(key string, fallback float64) float64 {
	if v := strings.TrimSpace(os.Getenv(key)); v != "" {
		if parsed, err := strconv.ParseFloat(v, 64); err == nil && parsed >= 0 {
			return parsed
		}
	}
	return fallback
}

func csvEnv(key string) []string {
	raw := strings.TrimSpace(os.Getenv(key))
	if raw == "" {
		return nil
	}
	parts := strings.Split(raw, ",")
	var out []string
	for _, part := range parts {
		if trimmed := strings.TrimSpace(part); trimmed != "" {
			out = append(out, trimmed)
		}
	}
	return out
}
