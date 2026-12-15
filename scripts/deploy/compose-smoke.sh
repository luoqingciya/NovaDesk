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

docker compose -f "${COMPOSE_FILE}" config -q

SIGNAL_HOST_PORT="${SIGNAL_PORT}" RELAY_HOST_PORT="${RELAY_PORT}" \
  docker compose -p "${PROJECT_NAME}" -f "${COMPOSE_FILE}" up -d --build --wait

python3 - <<PY
import urllib.request

for name, port in [("signal", ${SIGNAL_PORT}), ("relay", ${RELAY_PORT})]:
    for path in ("/healthz", "/readyz", "/info"):
        url = f"http://127.0.0.1:{port}{path}"
        with urllib.request.urlopen(url, timeout=5) as resp:
            if resp.status != 200:
                raise SystemExit(f"{name} {path} returned {resp.status}")
            body = resp.read().decode("utf-8")
            print(f"{name} {path}: {resp.status} {body.strip()}")
PY

echo "Docker Compose smoke test passed."
