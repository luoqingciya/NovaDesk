#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
TMP_DIR="$(mktemp -d)"
SRV_DIR="${TMP_DIR}/srv"

cleanup() {
  if [[ -x "${SRV_DIR}/stop.sh" ]]; then
    "${SRV_DIR}/stop.sh" || true
  fi
  rm -rf "${TMP_DIR}"
}
trap cleanup EXIT

read -r SIGNAL_PORT RELAY_PORT < <(
  python3 - <<'PY'
import socket
sockets = []
for _ in range(2):
    s = socket.socket()
    s.bind(("127.0.0.1", 0))
    sockets.append(s)
print(sockets[0].getsockname()[1], sockets[1].getsockname()[1])
for s in sockets:
    s.close()
PY
)

"${ROOT_DIR}/scripts/deploy/build-offline-bundle.sh" --version "v0.1.0-Alpha.2" --output-dir "${TMP_DIR}/out"

TARBALL="$(find "${TMP_DIR}/out" -name 'NovaDesk-server-offline-0.1.0-Alpha.2-linux-*.tar.gz' | head -n 1)"
test -f "${TARBALL}"
(cd "${TMP_DIR}/out" && sha256sum -c "$(basename "${TARBALL}.sha256")")

mkdir -p "${TMP_DIR}/extract"
tar -xzf "${TARBALL}" -C "${TMP_DIR}/extract"
BUNDLE_DIR="$(find "${TMP_DIR}/extract" -maxdepth 2 -type f -name 'install-offline.sh' -exec dirname {} \; | head -n 1)"
test -n "${BUNDLE_DIR}"

# Verify bundled compose.offline.yaml parses cleanly
docker compose -f "${BUNDLE_DIR}/docker/compose.offline.yaml" config -q

# Run air-gapped portable binary deployment end-to-end
"${BUNDLE_DIR}/install-offline.sh" \
  --runtime binary \
  --install-dir "${SRV_DIR}" \
  --signal-port "${SIGNAL_PORT}" \
  --relay-port "${RELAY_PORT}"

"${SRV_DIR}/bin/novadesk-ctl" --config "${SRV_DIR}/install.conf" status
"${SRV_DIR}/bin/novadesk-ctl" --config "${SRV_DIR}/install.conf" doctor
"${SRV_DIR}/stop.sh"
echo "Offline deployment bundle build & smoke test passed."
