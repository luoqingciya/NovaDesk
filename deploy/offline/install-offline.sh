#!/usr/bin/env bash
set -euo pipefail

BUNDLE_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

RUNTIME="docker"
INSTALL_DIR="/opt/novadesk"
SIGNAL_PORT="18081"
RELAY_PORT="18082"
PUBLIC_HOST="127.0.0.1"
SKIP_VERIFY="false"

usage() {
  cat <<'EOF'
NovaDesk Air-Gapped / Offline Server Installer

Usage: install-offline.sh [OPTIONS]
  --runtime docker|systemd|binary  Installation mode (default: docker)
  --install-dir <dir>              Target install directory (default: /opt/novadesk)
  --signal-port <port>             Signal port (default: 18081)
  --relay-port <port>              Relay port (default: 18082)
  --public-host <host>             Public IP/hostname advertised in RelayGrant URL (default: 127.0.0.1)
  --skip-verify                    Skip SHA256SUMS.txt checksum verification
EOF
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --runtime) RUNTIME="$2"; shift 2 ;;
    --install-dir) INSTALL_DIR="$2"; shift 2 ;;
    --signal-port) SIGNAL_PORT="$2"; shift 2 ;;
    --relay-port) RELAY_PORT="$2"; shift 2 ;;
    --public-host) PUBLIC_HOST="$2"; shift 2 ;;
    --skip-verify) SKIP_VERIFY="true"; shift ;;
    -h|--help) usage; exit 0 ;;
    *) echo "Unknown option: $1" >&2; usage; exit 1 ;;
  esac
done

if [[ "${RUNTIME}" != "docker" && "${RUNTIME}" != "systemd" && "${RUNTIME}" != "binary" ]]; then
  echo "ERROR: --runtime must be docker, systemd, or binary." >&2
  exit 1
fi

if [[ "${SKIP_VERIFY}" != "true" ]]; then
  echo "Verifying offline bundle checksums..."
  (cd "${BUNDLE_DIR}" && sha256sum -c SHA256SUMS.txt)
fi

VERSION="$(python3 -c 'import json, pathlib; print(json.loads(pathlib.Path("'"${BUNDLE_DIR}/MANIFEST.json"'").read_text())["version"])')"
CLEAN_VERSION="${VERSION#v}"
RELAY_PUBLIC_URL="ws://${PUBLIC_HOST}:${RELAY_PORT}/ws/relay/v1"

mkdir -p "${INSTALL_DIR}/bin"
cp "${BUNDLE_DIR}/bin/novadesk-ctl" "${INSTALL_DIR}/bin/novadesk-ctl"
chmod +x "${INSTALL_DIR}/bin/novadesk-ctl"

if [[ "${RUNTIME}" == "docker" ]]; then
  command -v docker >/dev/null 2>&1 || { echo "ERROR: docker is required." >&2; exit 1; }
  docker compose version >/dev/null 2>&1 || { echo "ERROR: docker compose v2 is required." >&2; exit 1; }

  IMAGES_ARCHIVE="${BUNDLE_DIR}/images/novadesk-images.tar.gz"
  if [[ ! -f "${IMAGES_ARCHIVE}" ]]; then
    echo "ERROR: offline bundle does not contain ${IMAGES_ARCHIVE}. Rebuild bundle with --with-docker-images or use --runtime systemd|binary." >&2
    exit 1
  fi

  echo "Loading offline Docker images..."
  docker load -i "${IMAGES_ARCHIVE}"

  KEYS_DIR="${INSTALL_DIR}/keys"
  mkdir -p "${KEYS_DIR}"
  chmod 0700 "${KEYS_DIR}"
  if [[ ! -f "${KEYS_DIR}/voucher_signing.key" || ! -f "${KEYS_DIR}/voucher_verify.pub" ]]; then
    "${BUNDLE_DIR}/bin/signal" -gen-keys "${KEYS_DIR}"
    chmod 0600 "${KEYS_DIR}/voucher_signing.key"
    chmod 0644 "${KEYS_DIR}/voucher_verify.pub"
  fi

  cp "${BUNDLE_DIR}/docker/compose.offline.yaml" "${INSTALL_DIR}/compose.offline.yaml"
  ENV_FILE="${INSTALL_DIR}/.env"
  cat > "${ENV_FILE}" <<EOF
NOVADESK_IMAGE_TAG=${CLEAN_VERSION}
NOVADESK_VERSION=${CLEAN_VERSION}
NOVADESK_LOG_LEVEL=info
NOVADESK_LEASE_TTL=60s
NOVADESK_SHUTDOWN_TIMEOUT=10s
NOVADESK_VOUCHER_TTL=30s
NOVADESK_PAIR_WAIT_TIMEOUT=15s
NOVADESK_RELAY_MAX_BYTES_PER_SEC=20971520
NOVADESK_RELAY_PUBLIC_URL=${RELAY_PUBLIC_URL}
NOVADESK_KEYS_DIR=${KEYS_DIR}
NOVADESK_BIND_IP=0.0.0.0
SIGNAL_HOST_PORT=${SIGNAL_PORT}
RELAY_HOST_PORT=${RELAY_PORT}
EOF

  cat > "${INSTALL_DIR}/install.conf" <<EOF
RUNTIME=docker
INSTALL_DIR=${INSTALL_DIR}
COMPOSE_PROJECT=novadesk-offline
COMPOSE_FILE=${INSTALL_DIR}/compose.offline.yaml
ENV_FILE=${ENV_FILE}
KEYS_DIR=${KEYS_DIR}
SIGNAL_PORT=${SIGNAL_PORT}
RELAY_PORT=${RELAY_PORT}
SIGNAL_IMAGE=novadesk-signal:${CLEAN_VERSION}
RELAY_IMAGE=novadesk-relay:${CLEAN_VERSION}
EOF

  docker compose --project-directory "${INSTALL_DIR}" --env-file "${ENV_FILE}" -p novadesk-offline -f "${INSTALL_DIR}/compose.offline.yaml" up -d --wait
  "${INSTALL_DIR}/bin/novadesk-ctl" --config "${INSTALL_DIR}/install.conf" doctor
  exit 0
fi

if [[ "${RUNTIME}" == "systemd" ]]; then
  if [[ "$(id -u)" -ne 0 ]]; then
    echo "ERROR: --runtime systemd requires root privileges." >&2
    exit 1
  fi
  if ! id -u novadesk >/dev/null 2>&1; then
    useradd --system --no-create-home --shell /usr/sbin/nologin novadesk
  fi
  install -m 0755 "${BUNDLE_DIR}/bin/signal" /usr/local/bin/novadesk-signal
  install -m 0755 "${BUNDLE_DIR}/bin/relay" /usr/local/bin/novadesk-relay
  ln -sf "${INSTALL_DIR}/bin/novadesk-ctl" /usr/local/bin/novadesk-ctl

  mkdir -p /etc/novadesk/keys
  if [[ ! -f /etc/novadesk/keys/voucher_signing.key || ! -f /etc/novadesk/keys/voucher_verify.pub ]]; then
    /usr/local/bin/novadesk-signal -gen-keys /etc/novadesk/keys
  fi
  chown -R novadesk:novadesk /etc/novadesk
  chmod 0750 /etc/novadesk /etc/novadesk/keys
  chmod 0600 /etc/novadesk/keys/voucher_signing.key
  chmod 0644 /etc/novadesk/keys/voucher_verify.pub

  cat > /etc/novadesk/server.env <<EOF
NOVADESK_VERSION=${CLEAN_VERSION}
NOVADESK_LOG_LEVEL=info
NOVADESK_LEASE_TTL=60s
NOVADESK_SHUTDOWN_TIMEOUT=10s
NOVADESK_VOUCHER_TTL=30s
NOVADESK_PAIR_WAIT_TIMEOUT=15s
NOVADESK_RELAY_MAX_BYTES_PER_SEC=20971520
NOVADESK_RELAY_PUBLIC_URL=${RELAY_PUBLIC_URL}
EOF

  cp "${BUNDLE_DIR}/systemd/novadesk-signal.service" /etc/systemd/system/novadesk-signal.service
  cp "${BUNDLE_DIR}/systemd/novadesk-relay.service" /etc/systemd/system/novadesk-relay.service
  sed -i "s/NOVADESK_LISTEN_ADDR=:18081/NOVADESK_LISTEN_ADDR=:${SIGNAL_PORT}/" /etc/systemd/system/novadesk-signal.service
  sed -i "s/NOVADESK_LISTEN_ADDR=:18082/NOVADESK_LISTEN_ADDR=:${RELAY_PORT}/" /etc/systemd/system/novadesk-relay.service

  cat > /etc/novadesk/install.conf <<EOF
RUNTIME=systemd
INSTALL_DIR=/etc/novadesk
ENV_FILE=/etc/novadesk/server.env
KEYS_DIR=/etc/novadesk/keys
SIGNAL_PORT=${SIGNAL_PORT}
RELAY_PORT=${RELAY_PORT}
EOF

  systemctl daemon-reload
  systemctl enable --now novadesk-signal novadesk-relay
  novadesk-ctl --config /etc/novadesk/install.conf doctor
  exit 0
fi

# Portable binary daemon mode (rootless)
mkdir -p "${INSTALL_DIR}/keys" "${INSTALL_DIR}/logs" "${INSTALL_DIR}/run"
chmod 0700 "${INSTALL_DIR}/keys"
cp "${BUNDLE_DIR}/bin/signal" "${INSTALL_DIR}/bin/signal"
cp "${BUNDLE_DIR}/bin/relay" "${INSTALL_DIR}/bin/relay"
chmod 0755 "${INSTALL_DIR}/bin/signal" "${INSTALL_DIR}/bin/relay"

if [[ ! -f "${INSTALL_DIR}/keys/voucher_signing.key" || ! -f "${INSTALL_DIR}/keys/voucher_verify.pub" ]]; then
  "${INSTALL_DIR}/bin/signal" -gen-keys "${INSTALL_DIR}/keys"
  chmod 0600 "${INSTALL_DIR}/keys/voucher_signing.key"
  chmod 0644 "${INSTALL_DIR}/keys/voucher_verify.pub"
fi

cat > "${INSTALL_DIR}/server.env" <<EOF
NOVADESK_VERSION=${CLEAN_VERSION}
NOVADESK_LOG_LEVEL=info
NOVADESK_LEASE_TTL=60s
NOVADESK_SHUTDOWN_TIMEOUT=10s
NOVADESK_VOUCHER_TTL=30s
NOVADESK_PAIR_WAIT_TIMEOUT=15s
NOVADESK_RELAY_MAX_BYTES_PER_SEC=20971520
NOVADESK_RELAY_PUBLIC_URL=${RELAY_PUBLIC_URL}
EOF

cat > "${INSTALL_DIR}/start.sh" <<EOF
#!/usr/bin/env bash
set -euo pipefail
set -a
source "${INSTALL_DIR}/server.env"
set +a
mkdir -p "${INSTALL_DIR}/logs" "${INSTALL_DIR}/run"

NOVADESK_LISTEN_ADDR=":${SIGNAL_PORT}" \
NOVADESK_VOUCHER_SIGNING_KEY_FILE="${INSTALL_DIR}/keys/voucher_signing.key" \
  nohup "${INSTALL_DIR}/bin/signal" </dev/null >"${INSTALL_DIR}/logs/signal.log" 2>&1 &
echo \$! > "${INSTALL_DIR}/run/signal.pid"

NOVADESK_LISTEN_ADDR=":${RELAY_PORT}" \
NOVADESK_VOUCHER_VERIFY_KEY_FILE="${INSTALL_DIR}/keys/voucher_verify.pub" \
  nohup "${INSTALL_DIR}/bin/relay" </dev/null >"${INSTALL_DIR}/logs/relay.log" 2>&1 &
echo \$! > "${INSTALL_DIR}/run/relay.pid"
EOF

cat > "${INSTALL_DIR}/stop.sh" <<EOF
#!/usr/bin/env bash
set -euo pipefail
for svc in signal relay; do
  pid_file="${INSTALL_DIR}/run/\${svc}.pid"
  if [[ -f "\${pid_file}" ]]; then
    pid="\$(cat "\${pid_file}")"
    if kill -0 "\${pid}" 2>/dev/null; then
      kill "\${pid}" || true
      for _ in \$(seq 1 20); do
        kill -0 "\${pid}" 2>/dev/null || break
        sleep 0.2
      done
    fi
    rm -f "\${pid_file}"
  fi
done
EOF
chmod 0755 "${INSTALL_DIR}/start.sh" "${INSTALL_DIR}/stop.sh"

cat > "${INSTALL_DIR}/install.conf" <<EOF
RUNTIME=binary
INSTALL_DIR=${INSTALL_DIR}
ENV_FILE=${INSTALL_DIR}/server.env
KEYS_DIR=${INSTALL_DIR}/keys
SIGNAL_PORT=${SIGNAL_PORT}
RELAY_PORT=${RELAY_PORT}
EOF

"${INSTALL_DIR}/stop.sh"
"${INSTALL_DIR}/start.sh"
"${INSTALL_DIR}/bin/novadesk-ctl" --config "${INSTALL_DIR}/install.conf" doctor
