#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
TMP_DIR="$(mktemp -d)"
SIGNAL_BIN="${TMP_DIR}/signal"
PORT="${NOVADESK_E2E_PORT:-18091}"
PID=""

cleanup() {
  if [ -n "${PID}" ] && kill -0 "${PID}" >/dev/null 2>&1; then
    kill "${PID}" >/dev/null 2>&1 || true
    wait "${PID}" >/dev/null 2>&1 || true
  fi
  rm -rf "${TMP_DIR}"
}
trap cleanup EXIT

(
  cd "${ROOT_DIR}/server"
  go build -o "${SIGNAL_BIN}" ./cmd/signal
)

NOVADESK_LISTEN_ADDR="127.0.0.1:${PORT}" \
NOVADESK_LEASE_TTL="15s" \
NOVADESK_CALL_SWEEP_INTERVAL="50ms" \
  "${SIGNAL_BIN}" >"${TMP_DIR}/signal.log" 2>&1 &
PID=$!

for _ in $(seq 1 30); do
  if python3 -c "import urllib.request; urllib.request.urlopen('http://127.0.0.1:${PORT}/healthz', timeout=1)" >/dev/null 2>&1; then
    break
  fi
  sleep 0.2
done

if ! python3 -c "import urllib.request; urllib.request.urlopen('http://127.0.0.1:${PORT}/healthz', timeout=1)" >/dev/null 2>&1; then
  cat "${TMP_DIR}/signal.log" >&2 || true
  echo "signal server failed to become healthy on port ${PORT}" >&2
  exit 1
fi

(
  cd "${ROOT_DIR}/client"
  NOVADESK_SIGNAL_WS_URL="ws://127.0.0.1:${PORT}/ws/v1" \
    cargo test -p novadesk-transport --test signaling_e2e -- --nocapture
)

echo "Cross-process Rust <-> Go signaling E2E suite passed."
