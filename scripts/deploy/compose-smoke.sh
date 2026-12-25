#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
COMPOSE_FILE="${ROOT_DIR}/deploy/docker/compose.yaml"
PROJECT_NAME="novadesk-smoke-$$"
SIGNAL_PORT="${SIGNAL_HOST_PORT:-18081}"
RELAY_PORT="${RELAY_HOST_PORT:-18082}"

cleanup() {
  docker compose -p "${PROJECT_NAME}" -f "${COMPOSE_FILE}" down -v --remove-orphans >/dev/null 2>&1 || true
}
trap cleanup EXIT

# Ephemeral test-only Ed25519 keypair for CI smoke testing (never used in production).
export NOVADESK_VOUCHER_SIGNING_KEY_HEX="${NOVADESK_VOUCHER_SIGNING_KEY_HEX:-0102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f20}"
export NOVADESK_VOUCHER_VERIFY_KEY_HEX="${NOVADESK_VOUCHER_VERIFY_KEY_HEX:-79b5562e8fe654f94078b112e8a98ba7901f853ae695bed7e0e3910bad049664}"

docker compose -f "${COMPOSE_FILE}" config -q

SIGNAL_HOST_PORT="${SIGNAL_PORT}" RELAY_HOST_PORT="${RELAY_PORT}" \
  docker compose -p "${PROJECT_NAME}" -f "${COMPOSE_FILE}" up -d --build --wait

FP_BEFORE="$(
python3 - <<PY
import json, urllib.request

fingerprints = {}
for name, port in [("signal", ${SIGNAL_PORT}), ("relay", ${RELAY_PORT})]:
    for path in ("/healthz", "/readyz", "/info"):
        url = f"http://127.0.0.1:{port}{path}"
        with urllib.request.urlopen(url, timeout=5) as resp:
            if resp.status != 200:
                raise SystemExit(f"{name} {path} returned {resp.status}")
            body = resp.read().decode("utf-8")
            print(f"{name} {path}: {resp.status} {body.strip()}")
            if path == "/info":
                fingerprints[name] = json.loads(body).get("voucher_key_fingerprint", "")

assert fingerprints["signal"], f"missing signal fingerprint: {fingerprints}"
assert fingerprints["signal"] == fingerprints["relay"], f"key mismatch: {fingerprints}"
print(fingerprints["signal"], end="")
PY
)"
# Extract last line fingerprint cleanly
FP_BEFORE="$(echo "${FP_BEFORE}" | tail -n 1)"

SIGNAL_HOST_PORT="${SIGNAL_PORT}" RELAY_HOST_PORT="${RELAY_PORT}" \
  docker compose -p "${PROJECT_NAME}" -f "${COMPOSE_FILE}" restart signal relay

python3 - <<PY
import json, time, urllib.request

fp_before = "${FP_BEFORE}"
for name, port in [("signal", ${SIGNAL_PORT}), ("relay", ${RELAY_PORT})]:
    ready = False
    for _ in range(60):
        try:
            with urllib.request.urlopen(f"http://127.0.0.1:{port}/readyz", timeout=2) as resp:
                if resp.status == 200:
                    ready = True
                    break
        except Exception:
            time.sleep(0.5)
    if not ready:
        raise SystemExit(f"{name} failed to become ready after restart")

    for path in ("/healthz", "/readyz", "/info"):
        with urllib.request.urlopen(f"http://127.0.0.1:{port}{path}", timeout=5) as resp:
            if resp.status != 200:
                raise SystemExit(f"post-restart {name} {path} returned {resp.status}")
            body = resp.read().decode("utf-8")
            print(f"post-restart {name} {path}: {resp.status} {body.strip()}")
            if path == "/info":
                fp_after = json.loads(body).get("voucher_key_fingerprint", "")
                assert fp_after == fp_before, f"{name} fingerprint drifted: {fp_before} != {fp_after}"

print("Docker Compose smoke & restart identity stability test passed.")
PY
