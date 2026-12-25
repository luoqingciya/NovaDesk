#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../.." 2>/dev/null && pwd || true)"

RUNTIME="docker"
DOMAIN=""
TLS_MODE="off"
TLS_CERT=""
TLS_KEY=""
SIGNAL_PORT="18081"
RELAY_PORT="18082"
STUN_PORT="3478"
PUBLIC_HOST=""
RELAY_PUBLIC_URL_OVERRIDE=""
BIND_IP="0.0.0.0"
VERSION="v0.1.0-Beta.5"
INSTALL_DIR="/opt/novadesk"
REPO="luoqingciya/NovaDesk"
REGISTRY=""
BUILD_LOCAL="false"
NON_INTERACTIVE="false"

format_url_host() {
  local host="$1"
  if [[ "${host}" == *:* && "${host}" != \[*\] ]]; then
    echo "[${host}]"
  else
    echo "${host}"
  fi
}

usage() {
  cat <<'EOF'
NovaDesk Server Online Installer

Usage: install.sh [OPTIONS]
  --runtime docker|systemd       Deployment runtime (default: docker)
  --domain <fqdn>                Public domain name (sets default --public-host; required for --tls auto)
  --tls off|auto|custom          TLS mode (default: off; auto uses Caddy Let's Encrypt on docker; custom uses --tls-cert/--tls-key)
  --tls-cert <path>              PEM certificate path for --tls custom
  --tls-key <path>               PEM private key path for --tls custom
  --signal-port <port>           Signal host port (default: 18081)
  --relay-port <port>            Relay host port (default: 18082)
  --stun-port <port>             STUN UDP port on signal for NAT hole punching, or 0 to disable (default: 3478)
  --public-host <host>           Public IP (IPv4/IPv6) or domain advertised in RelayGrant URL
  --relay-public-url <url>       Explicit ws:// or wss:// URL for RelayGrant (overrides host/port assembly)
  --bind-ip <ip>                 Bind IP for host ports (default: 0.0.0.0, or 127.0.0.1 for --tls auto)
  --version <tag>                Release tag/version (default: v0.1.0-Beta.5)
  --install-dir <dir>            Installation directory (default: /opt/novadesk)
  --repo <owner/repo>            GitHub repository (default: luoqingciya/NovaDesk)
  --registry <prefix>            Container registry prefix (default: ghcr.io/<repo>)
  --build-local                  Build images/binaries from local checkout instead of pulling
  --non-interactive              Run without interactive prompts
EOF
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --runtime) RUNTIME="$2"; shift 2 ;;
    --domain) DOMAIN="$2"; shift 2 ;;
    --tls) TLS_MODE="$2"; shift 2 ;;
    --tls-cert) TLS_CERT="$2"; shift 2 ;;
    --tls-key) TLS_KEY="$2"; shift 2 ;;
    --signal-port) SIGNAL_PORT="$2"; shift 2 ;;
    --relay-port) RELAY_PORT="$2"; shift 2 ;;
    --stun-port) STUN_PORT="$2"; shift 2 ;;
    --public-host) PUBLIC_HOST="$2"; shift 2 ;;
    --relay-public-url) RELAY_PUBLIC_URL_OVERRIDE="$2"; shift 2 ;;
    --bind-ip) BIND_IP="$2"; shift 2 ;;
    --version) VERSION="$2"; shift 2 ;;
    --install-dir) INSTALL_DIR="$2"; shift 2 ;;
    --repo) REPO="$2"; shift 2 ;;
    --registry) REGISTRY="$2"; shift 2 ;;
    --build-local) BUILD_LOCAL="true"; shift ;;
    --non-interactive) NON_INTERACTIVE="true"; shift ;;
    -h|--help) usage; exit 0 ;;
    *) echo "Unknown option: $1" >&2; usage; exit 1 ;;
  esac
done

REPO_LOWER="$(echo "${REPO}" | tr '[:upper:]' '[:lower:]')"
REGISTRY="${REGISTRY:-ghcr.io/${REPO_LOWER}}"
CLEAN_VERSION="${VERSION#v}"

if [[ "${RUNTIME}" != "docker" && "${RUNTIME}" != "systemd" ]]; then
  echo "ERROR: --runtime must be 'docker' or 'systemd'." >&2
  exit 1
fi

if [[ "${TLS_MODE}" != "off" && "${TLS_MODE}" != "auto" && "${TLS_MODE}" != "custom" ]]; then
  echo "ERROR: --tls must be 'off', 'auto', or 'custom'." >&2
  exit 1
fi

if [[ "${TLS_MODE}" == "auto" ]]; then
  if [[ "${RUNTIME}" != "docker" ]]; then
    echo "ERROR: --tls auto is currently supported only with --runtime docker." >&2
    exit 1
  fi
  if [[ -z "${DOMAIN}" ]]; then
    echo "ERROR: --domain <fqdn> is required when --tls auto is set." >&2
    exit 1
  fi
fi

if [[ "${TLS_MODE}" == "custom" ]]; then
  if [[ -z "${TLS_CERT}" || -z "${TLS_KEY}" || ! -f "${TLS_CERT}" || ! -f "${TLS_KEY}" ]]; then
    echo "ERROR: --tls custom requires readable --tls-cert and --tls-key files." >&2
    exit 1
  fi
fi

if [[ -z "${PUBLIC_HOST}" ]]; then
  if [[ -n "${DOMAIN}" ]]; then
    PUBLIC_HOST="${DOMAIN}"
  else
    PUBLIC_HOST="127.0.0.1"
  fi
fi

URL_HOST="$(format_url_host "${PUBLIC_HOST}")"
if [[ -n "${RELAY_PUBLIC_URL_OVERRIDE}" ]]; then
  RELAY_PUBLIC_URL="${RELAY_PUBLIC_URL_OVERRIDE}"
elif [[ "${TLS_MODE}" == "auto" ]]; then
  RELAY_PUBLIC_URL="wss://${DOMAIN}/ws/relay/v1"
  BIND_IP="127.0.0.1"
elif [[ "${TLS_MODE}" == "custom" ]]; then
  RELAY_PUBLIC_URL="wss://${URL_HOST}:${RELAY_PORT}/ws/relay/v1"
else
  RELAY_PUBLIC_URL="ws://${URL_HOST}:${RELAY_PORT}/ws/relay/v1"
fi

STUN_LISTEN_ADDR=""
if [[ "${STUN_PORT}" != "0" && -n "${STUN_PORT}" ]]; then
  STUN_LISTEN_ADDR=":${STUN_PORT}"
fi

fetch_repo_file() {
  local rel_path="$1"
  local dest="$2"
  if [[ -n "${REPO_ROOT}" && -f "${REPO_ROOT}/${rel_path}" ]]; then
    cp "${REPO_ROOT}/${rel_path}" "${dest}"
  else
    curl -fsSL "https://raw.githubusercontent.com/${REPO}/${VERSION}/${rel_path}" -o "${dest}"
  fi
}

mkdir -p "${INSTALL_DIR}" "${INSTALL_DIR}/bin"

fetch_repo_file "deploy/scripts/novadesk-ctl.sh" "${INSTALL_DIR}/bin/novadesk-ctl"
chmod +x "${INSTALL_DIR}/bin/novadesk-ctl"
if [[ -w "/usr/local/bin" ]]; then
  ln -sf "${INSTALL_DIR}/bin/novadesk-ctl" /usr/local/bin/novadesk-ctl
fi

if [[ "${RUNTIME}" == "docker" ]]; then
  command -v docker >/dev/null 2>&1 || { echo "ERROR: docker is required." >&2; exit 1; }
  docker compose version >/dev/null 2>&1 || { echo "ERROR: docker compose v2 is required." >&2; exit 1; }

  KEYS_DIR="${INSTALL_DIR}/keys"
  mkdir -p "${KEYS_DIR}"
  chmod 0700 "${KEYS_DIR}"
  if [[ "$(id -u)" -eq 0 ]]; then
    chown 10001:10001 "${KEYS_DIR}"
  fi

  fetch_repo_file "deploy/docker/compose.prod.yaml" "${INSTALL_DIR}/compose.prod.yaml"
  SIGNAL_IMAGE="${REGISTRY}/signal"
  RELAY_IMAGE="${REGISTRY}/relay"
  IMAGE_TAG="${VERSION}"

  if [[ "${BUILD_LOCAL}" == "true" ]]; then
    if [[ -z "${REPO_ROOT}" || ! -f "${REPO_ROOT}/server/Dockerfile" ]]; then
      echo "ERROR: --build-local requires running from the NovaDesk repository checkout." >&2
      exit 1
    fi
    SIGNAL_IMAGE="novadesk-signal"
    RELAY_IMAGE="novadesk-relay"
    IMAGE_TAG="${CLEAN_VERSION}"
    docker build -f "${REPO_ROOT}/server/Dockerfile" --target signal -t "${SIGNAL_IMAGE}:${IMAGE_TAG}" "${REPO_ROOT}/server"
    docker build -f "${REPO_ROOT}/server/Dockerfile" --target relay -t "${RELAY_IMAGE}:${IMAGE_TAG}" "${REPO_ROOT}/server"
  else
    docker pull "${SIGNAL_IMAGE}:${IMAGE_TAG}"
    docker pull "${RELAY_IMAGE}:${IMAGE_TAG}"
  fi

  if [[ ! -f "${KEYS_DIR}/voucher_signing.key" || ! -f "${KEYS_DIR}/voucher_verify.pub" ]]; then
    docker run --rm --entrypoint /usr/local/bin/signal \
      -v "${KEYS_DIR}:/keys" \
      "${SIGNAL_IMAGE}:${IMAGE_TAG}" \
      -gen-keys /keys
    chmod 0600 "${KEYS_DIR}/voucher_signing.key"
    chmod 0644 "${KEYS_DIR}/voucher_verify.pub"
    if [[ "$(id -u)" -eq 0 ]]; then
      chown 10001:10001 "${KEYS_DIR}/voucher_signing.key" "${KEYS_DIR}/voucher_verify.pub"
    fi
  fi

  TLS_COMPOSE_PATH=""
  CADDYFILE_PATH="${INSTALL_DIR}/Caddyfile"
  TLS_CERT_DEST=""
  TLS_KEY_DEST=""
  TRUSTED_PROXIES=""
  if [[ "${TLS_MODE}" == "auto" ]]; then
    fetch_repo_file "deploy/docker/compose.tls.yaml" "${INSTALL_DIR}/compose.tls.yaml"
    fetch_repo_file "deploy/docker/Caddyfile.template" "${INSTALL_DIR}/Caddyfile.template"
    sed "s/\${NOVADESK_DOMAIN}/${DOMAIN}/g" "${INSTALL_DIR}/Caddyfile.template" > "${CADDYFILE_PATH}"
    TLS_COMPOSE_PATH="${INSTALL_DIR}/compose.tls.yaml"
    TRUSTED_PROXIES="127.0.0.1/32,10.0.0.0/8,172.16.0.0/12,192.168.0.0/16"
  elif [[ "${TLS_MODE}" == "custom" ]]; then
    mkdir -p "${INSTALL_DIR}/certs"
    chmod 0700 "${INSTALL_DIR}/certs"
    cp "${TLS_CERT}" "${INSTALL_DIR}/certs/server.crt"
    cp "${TLS_KEY}" "${INSTALL_DIR}/certs/server.key"
    chmod 0644 "${INSTALL_DIR}/certs/server.crt"
    chmod 0600 "${INSTALL_DIR}/certs/server.key"
    if [[ "$(id -u)" -eq 0 ]]; then
      chown -R 10001:10001 "${INSTALL_DIR}/certs"
    fi
    TLS_CERT_DEST="${INSTALL_DIR}/certs/server.crt"
    TLS_KEY_DEST="${INSTALL_DIR}/certs/server.key"
    fetch_repo_file "deploy/docker/compose.tls-custom.yaml" "${INSTALL_DIR}/compose.tls-custom.yaml"
    TLS_COMPOSE_PATH="${INSTALL_DIR}/compose.tls-custom.yaml"
  fi

  ENV_FILE="${INSTALL_DIR}/.env"
  cat > "${ENV_FILE}" <<EOF
NOVADESK_SIGNAL_IMAGE=${SIGNAL_IMAGE}
NOVADESK_RELAY_IMAGE=${RELAY_IMAGE}
NOVADESK_IMAGE_TAG=${IMAGE_TAG}
NOVADESK_VERSION=${CLEAN_VERSION}
NOVADESK_LOG_LEVEL=info
NOVADESK_LEASE_TTL=60s
NOVADESK_SHUTDOWN_TIMEOUT=10s
NOVADESK_VOUCHER_TTL=30s
NOVADESK_PAIR_WAIT_TIMEOUT=15s
NOVADESK_RELAY_MAX_BYTES_PER_SEC=20971520
NOVADESK_RELAY_PUBLIC_URL=${RELAY_PUBLIC_URL}
NOVADESK_STUN_LISTEN_ADDR=${STUN_LISTEN_ADDR}
NOVADESK_KEYS_DIR=${KEYS_DIR}
NOVADESK_BIND_IP=${BIND_IP}
NOVADESK_STUN_BIND_IP=0.0.0.0
NOVADESK_TRUSTED_PROXIES=${TRUSTED_PROXIES}
SIGNAL_HOST_PORT=${SIGNAL_PORT}
RELAY_HOST_PORT=${RELAY_PORT}
STUN_HOST_PORT=${STUN_PORT}
NOVADESK_CADDYFILE=${CADDYFILE_PATH}
NOVADESK_TLS_CERT_PATH=${TLS_CERT_DEST}
NOVADESK_TLS_KEY_PATH=${TLS_KEY_DEST}
EOF

  cat > "${INSTALL_DIR}/install.conf" <<EOF
RUNTIME=docker
INSTALL_DIR=${INSTALL_DIR}
COMPOSE_PROJECT=novadesk
COMPOSE_FILE=${INSTALL_DIR}/compose.prod.yaml
TLS_COMPOSE_FILE=${TLS_COMPOSE_PATH}
TLS_MODE=${TLS_MODE}
ENV_FILE=${ENV_FILE}
KEYS_DIR=${KEYS_DIR}
SIGNAL_PORT=${SIGNAL_PORT}
RELAY_PORT=${RELAY_PORT}
STUN_PORT=${STUN_PORT}
SIGNAL_IMAGE=${SIGNAL_IMAGE}:${IMAGE_TAG}
RELAY_IMAGE=${RELAY_IMAGE}:${IMAGE_TAG}
EOF

  FILES=(-f "${INSTALL_DIR}/compose.prod.yaml")
  if [[ -n "${TLS_COMPOSE_PATH}" ]]; then
    FILES+=(-f "${TLS_COMPOSE_PATH}")
  fi
  docker compose --project-directory "${INSTALL_DIR}" --env-file "${ENV_FILE}" -p novadesk "${FILES[@]}" up -d --wait
  "${INSTALL_DIR}/bin/novadesk-ctl" --config "${INSTALL_DIR}/install.conf" doctor
  exit 0
fi

# Systemd bare-metal online deployment
if [[ "$(id -u)" -ne 0 ]]; then
  echo "ERROR: --runtime systemd requires root privileges." >&2
  exit 1
fi

ARCH="$(uname -m)"
case "${ARCH}" in
  x86_64|amd64) GOARCH="amd64" ;;
  aarch64|arm64) GOARCH="arm64" ;;
  *) echo "ERROR: unsupported architecture ${ARCH}" >&2; exit 1 ;;
esac

TMP_DL="$(mktemp -d)"
trap 'rm -rf "${TMP_DL}"' EXIT

if [[ "${BUILD_LOCAL}" == "true" ]]; then
  if [[ -z "${REPO_ROOT}" || ! -f "${REPO_ROOT}/server/go.mod" ]]; then
    echo "ERROR: --build-local requires running from the NovaDesk repository checkout." >&2
    exit 1
  fi
  (
    cd "${REPO_ROOT}/server"
    CGO_ENABLED=0 GOOS=linux GOARCH="${GOARCH}" go build -trimpath -ldflags="-s -w" -o "${TMP_DL}/signal" ./cmd/signal
    CGO_ENABLED=0 GOOS=linux GOARCH="${GOARCH}" go build -trimpath -ldflags="-s -w" -o "${TMP_DL}/relay" ./cmd/relay
  )
else
  TARBALL="NovaDesk-server-offline-${CLEAN_VERSION}-linux-${GOARCH}.tar.gz"
  curl -fsSL "https://github.com/${REPO}/releases/download/${VERSION}/${TARBALL}" -o "${TMP_DL}/${TARBALL}"
  tar -xzf "${TMP_DL}/${TARBALL}" -C "${TMP_DL}"
  BUNDLE_ROOT="$(find "${TMP_DL}" -maxdepth 2 -type f -name 'install-offline.sh' -exec dirname {} \; | head -n 1)"
  if [[ -z "${BUNDLE_ROOT}" ]]; then
    echo "ERROR: invalid release bundle archive." >&2
    exit 1
  fi
  cp "${BUNDLE_ROOT}/bin/signal" "${TMP_DL}/signal"
  cp "${BUNDLE_ROOT}/bin/relay" "${TMP_DL}/relay"
fi

if ! id -u novadesk >/dev/null 2>&1; then
  useradd --system --no-create-home --shell /usr/sbin/nologin novadesk
fi

install -m 0755 "${TMP_DL}/signal" /usr/local/bin/novadesk-signal
install -m 0755 "${TMP_DL}/relay" /usr/local/bin/novadesk-relay

mkdir -p /etc/novadesk/keys
if [[ ! -f /etc/novadesk/keys/voucher_signing.key || ! -f /etc/novadesk/keys/voucher_verify.pub ]]; then
  /usr/local/bin/novadesk-signal -gen-keys /etc/novadesk/keys
fi

SYS_TLS_CERT=""
SYS_TLS_KEY=""
if [[ "${TLS_MODE}" == "custom" ]]; then
  mkdir -p /etc/novadesk/certs
  cp "${TLS_CERT}" /etc/novadesk/certs/server.crt
  cp "${TLS_KEY}" /etc/novadesk/certs/server.key
  chmod 0750 /etc/novadesk/certs
  chmod 0644 /etc/novadesk/certs/server.crt
  chmod 0600 /etc/novadesk/certs/server.key
  SYS_TLS_CERT="/etc/novadesk/certs/server.crt"
  SYS_TLS_KEY="/etc/novadesk/certs/server.key"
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
NOVADESK_STUN_LISTEN_ADDR=${STUN_LISTEN_ADDR}
NOVADESK_TLS_CERT_FILE=${SYS_TLS_CERT}
NOVADESK_TLS_KEY_FILE=${SYS_TLS_KEY}
EOF

fetch_repo_file "deploy/systemd/novadesk-signal.service" /etc/systemd/system/novadesk-signal.service
fetch_repo_file "deploy/systemd/novadesk-relay.service" /etc/systemd/system/novadesk-relay.service
sed -i "s/NOVADESK_LISTEN_ADDR=:18081/NOVADESK_LISTEN_ADDR=:${SIGNAL_PORT}/" /etc/systemd/system/novadesk-signal.service
sed -i "s/NOVADESK_LISTEN_ADDR=:18082/NOVADESK_LISTEN_ADDR=:${RELAY_PORT}/" /etc/systemd/system/novadesk-relay.service

cat > /etc/novadesk/install.conf <<EOF
RUNTIME=systemd
INSTALL_DIR=/etc/novadesk
ENV_FILE=/etc/novadesk/server.env
KEYS_DIR=/etc/novadesk/keys
TLS_MODE=${TLS_MODE}
SIGNAL_PORT=${SIGNAL_PORT}
RELAY_PORT=${RELAY_PORT}
STUN_PORT=${STUN_PORT}
EOF

systemctl daemon-reload
systemctl enable --now novadesk-signal novadesk-relay
novadesk-ctl --config /etc/novadesk/install.conf doctor
