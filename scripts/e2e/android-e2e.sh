#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
TMP_DIR="$(mktemp -d)"
SIGNAL_BIN="${TMP_DIR}/signal"
RELAY_BIN="${TMP_DIR}/relay"
SIGNAL_PORT="${NOVADESK_E2E_SIGNAL_PORT:-18101}"
RELAY_PORT="${NOVADESK_E2E_RELAY_PORT:-18102}"
SIGNAL_PID=""
RELAY_PID=""

SIGNING_SEED_HEX="0102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f20"
VERIFY_PUB_HEX="79b5562e8fe654f94078b112e8a98ba7901f853ae695bed7e0e3910bad049664"

cleanup() {
  for pid in "${SIGNAL_PID}" "${RELAY_PID}"; do
    if [ -n "${pid}" ] && kill -0 "${pid}" >/dev/null 2>&1; then
      kill "${pid}" >/dev/null 2>&1 || true
      wait "${pid}" >/dev/null 2>&1 || true
    fi
  done
  rm -rf "${TMP_DIR}"
}
trap cleanup EXIT

python3 "${ROOT_DIR}/scripts/ci/check_android_manifest.py"

(
  cd "${ROOT_DIR}/server"
  go build -o "${SIGNAL_BIN}" ./cmd/signal
  go build -o "${RELAY_BIN}" ./cmd/relay
)

NOVADESK_LISTEN_ADDR="127.0.0.1:${RELAY_PORT}" \
NOVADESK_PAIR_WAIT_TIMEOUT="5s" \
NOVADESK_VOUCHER_VERIFY_KEY_HEX="${VERIFY_PUB_HEX}" \
  "${RELAY_BIN}" >"${TMP_DIR}/relay.log" 2>&1 &
RELAY_PID=$!

NOVADESK_LISTEN_ADDR="127.0.0.1:${SIGNAL_PORT}" \
NOVADESK_LEASE_TTL="30s" \
NOVADESK_CALL_SWEEP_INTERVAL="50ms" \
NOVADESK_RELAY_PUBLIC_URL="ws://127.0.0.1:${RELAY_PORT}/ws/relay/v1" \
NOVADESK_VOUCHER_SIGNING_KEY_HEX="${SIGNING_SEED_HEX}" \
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

(
  cd "${ROOT_DIR}/client"
  NOVADESK_SIGNAL_WS_URL="ws://127.0.0.1:${SIGNAL_PORT}/ws/v1" \
  NOVADESK_RELAY_WS_URL="ws://127.0.0.1:${RELAY_PORT}/ws/relay/v1" \
    cargo test -p novadesk-platform-android --test android_controller_e2e -- --nocapture
)

sleep 0.1
python3 - <<PY
import json, urllib.request
with urllib.request.urlopen("http://127.0.0.1:${SIGNAL_PORT}/info", timeout=3) as resp:
    data = json.loads(resp.read().decode("utf-8"))
    print("Signal /info post-android-E2E:", data)
    assert data["active_sessions"] == 0, f"leaked active_sessions: {data}"
with urllib.request.urlopen("http://127.0.0.1:${RELAY_PORT}/info", timeout=3) as resp:
    data = json.loads(resp.read().decode("utf-8"))
    print("Relay /info post-android-E2E:", data)
    assert data["active_relays"] == 0, f"leaked active_relays: {data}"
    assert data["waiting_peers"] == 0, f"leaked waiting_peers: {data}"
PY

echo "Cross-process Android controller E2E suite passed."
