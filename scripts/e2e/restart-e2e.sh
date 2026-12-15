#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
TMP_DIR="$(mktemp -d)"
KEYS_DIR="${TMP_DIR}/keys"
SIGNAL_BIN="${TMP_DIR}/signal"
RELAY_BIN="${TMP_DIR}/relay"
SIGNAL_PORT="${NOVADESK_E2E_SIGNAL_PORT:-18103}"
RELAY_PORT="${NOVADESK_E2E_RELAY_PORT:-18104}"
SIGNAL_PID=""
RELAY_PID=""

stop_servers() {
  for pid in "${SIGNAL_PID}" "${RELAY_PID}"; do
    if [ -n "${pid}" ] && kill -0 "${pid}" >/dev/null 2>&1; then
      kill -TERM "${pid}" >/dev/null 2>&1 || true
      wait "${pid}" >/dev/null 2>&1 || true
    fi
  done
  SIGNAL_PID=""
  RELAY_PID=""
}

cleanup() {
  stop_servers
  rm -rf "${TMP_DIR}"
}
trap cleanup EXIT

(
  cd "${ROOT_DIR}/server"
  go build -o "${SIGNAL_BIN}" ./cmd/signal
  go build -o "${RELAY_BIN}" ./cmd/relay
)

"${SIGNAL_BIN}" -gen-keys "${KEYS_DIR}"

start_servers() {
  NOVADESK_LISTEN_ADDR="127.0.0.1:${RELAY_PORT}" \
  NOVADESK_PAIR_WAIT_TIMEOUT="5s" \
  NOVADESK_VOUCHER_VERIFY_KEY_FILE="${KEYS_DIR}/voucher_verify.pub" \
    "${RELAY_BIN}" >"${TMP_DIR}/relay.log" 2>&1 &
  RELAY_PID=$!

  NOVADESK_LISTEN_ADDR="127.0.0.1:${SIGNAL_PORT}" \
  NOVADESK_LEASE_TTL="30s" \
  NOVADESK_CALL_SWEEP_INTERVAL="50ms" \
  NOVADESK_RELAY_PUBLIC_URL="ws://127.0.0.1:${RELAY_PORT}/ws/relay/v1" \
  NOVADESK_VOUCHER_SIGNING_KEY_FILE="${KEYS_DIR}/voucher_signing.key" \
    "${SIGNAL_BIN}" >"${TMP_DIR}/signal.log" 2>&1 &
  SIGNAL_PID=$!

  for port in "${RELAY_PORT}" "${SIGNAL_PORT}"; do
    ok=0
    for _ in $(seq 1 30); do
      if python3 -c "import urllib.request; urllib.request.urlopen('http://127.0.0.1:${port}/healthz', timeout=1)" >/dev/null 2>&1; then
        ok=1
        break
      fi
      sleep 0.2
    done
    if [ "${ok}" -ne 1 ]; then
      cat "${TMP_DIR}/signal.log" "${TMP_DIR}/relay.log" >&2 || true
      echo "service on port ${port} failed to become healthy" >&2
      exit 1
    fi
  done
}

fetch_fingerprints() {
  python3 - <<PY
import json, urllib.request
sig = json.loads(urllib.request.urlopen("http://127.0.0.1:${SIGNAL_PORT}/info", timeout=3).read())
rel = json.loads(urllib.request.urlopen("http://127.0.0.1:${RELAY_PORT}/info", timeout=3).read())
assert sig["voucher_key_fingerprint"], sig
assert sig["voucher_key_fingerprint"] == rel["voucher_key_fingerprint"], (sig, rel)
print(sig["voucher_key_fingerprint"])
PY
}

# Boot 1
start_servers
FP1="$(fetch_fingerprints)"
echo "Boot 1 voucher_key_fingerprint: ${FP1}"

(
  cd "${ROOT_DIR}/client"
  NOVADESK_SIGNAL_WS_URL="ws://127.0.0.1:${SIGNAL_PORT}/ws/v1" \
  NOVADESK_RELAY_WS_URL="ws://127.0.0.1:${RELAY_PORT}/ws/relay/v1" \
    cargo test -p novadesk-transport --test restart_e2e -- --nocapture
)

# Graceful restart with persisted key files
stop_servers
start_servers
FP2="$(fetch_fingerprints)"
echo "Boot 2 voucher_key_fingerprint: ${FP2}"
if [ "${FP1}" != "${FP2}" ]; then
  echo "Server voucher_key_fingerprint drifted across restart: ${FP1} != ${FP2}" >&2
  exit 1
fi

(
  cd "${ROOT_DIR}/client"
  NOVADESK_SIGNAL_WS_URL="ws://127.0.0.1:${SIGNAL_PORT}/ws/v1" \
  NOVADESK_RELAY_WS_URL="ws://127.0.0.1:${RELAY_PORT}/ws/relay/v1" \
    cargo test -p novadesk-transport --test restart_e2e -- --nocapture
)

sleep 0.1
python3 - <<PY
import json, urllib.request
sig = json.loads(urllib.request.urlopen("http://127.0.0.1:${SIGNAL_PORT}/info", timeout=3).read())
rel = json.loads(urllib.request.urlopen("http://127.0.0.1:${RELAY_PORT}/info", timeout=3).read())
assert sig["active_sessions"] == 0, sig
assert rel["active_relays"] == 0, rel
assert rel["waiting_peers"] == 0, rel
print("Post-restart /info clean:", sig, rel)
PY

echo "Restart persistence & client re-online E2E suite passed."
