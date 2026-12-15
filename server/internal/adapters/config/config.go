package config

import (
	"os"
	"time"
)

type Config struct {
	ListenAddr        string
	ShutdownTimeout   time.Duration
	LogLevel          string
	LeaseTTL          time.Duration
	CallSweepInterval time.Duration
	Version           string
}

func LoadFromEnv(defaultAddr string) Config {
	return Config{
		ListenAddr:        envOrDefault("NOVADESK_LISTEN_ADDR", defaultAddr),
		ShutdownTimeout:   durationEnvOrDefault("NOVADESK_SHUTDOWN_TIMEOUT", 10*time.Second),
		LogLevel:          envOrDefault("NOVADESK_LOG_LEVEL", "info"),
		LeaseTTL:          durationEnvOrDefault("NOVADESK_LEASE_TTL", 60*time.Second),
		CallSweepInterval: durationEnvOrDefault("NOVADESK_CALL_SWEEP_INTERVAL", 500*time.Millisecond),
		Version:           envOrDefault("NOVADESK_VERSION", "0.1.0-m1"),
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
