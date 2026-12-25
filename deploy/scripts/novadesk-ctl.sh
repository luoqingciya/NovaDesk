#!/usr/bin/env bash
set -euo pipefail

CONFIG_FILE="${NOVADESK_INSTALL_CONF:-}"
ARGS=()
while [[ $# -gt 0 ]]; do
  case "$1" in
    --config)
      CONFIG_FILE="$2"
      shift 2
      ;;
    *)
      ARGS+=("$1")
      shift
      ;;
  esac
done

if [[ -z "${CONFIG_FILE}" ]]; then
  if [[ -f "/etc/novadesk/install.conf" ]]; then
    CONFIG_FILE="/etc/novadesk/install.conf"
  elif [[ -f "/opt/novadesk/install.conf" ]]; then
    CONFIG_FILE="/opt/novadesk/install.conf"
  elif [[ -f "./install.conf" ]]; then
    CONFIG_FILE="./install.conf"
  fi
fi

if [[ -z "${CONFIG_FILE}" || ! -f "${CONFIG_FILE}" ]]; then
  echo "ERROR: install.conf not found. Pass --config <path> or set NOVADESK_INSTALL_CONF." >&2
  exit 1
fi

# shellcheck disable=SC1090
source "${CONFIG_FILE}"

CMD="${ARGS[0]:-help}"
SUB_ARG="${ARGS[1]:-}"

compose_cmd() {
  local files=(-f "${COMPOSE_FILE}")
  if [[ -n "${TLS_COMPOSE_FILE:-}" && -f "${TLS_COMPOSE_FILE}" ]]; then
    files+=(-f "${TLS_COMPOSE_FILE}")
  fi
  docker compose --project-directory "${INSTALL_DIR}" --env-file "${ENV_FILE}" -p "${COMPOSE_PROJECT:-novadesk}" "${files[@]}" "$@"
}

check_endpoints() {
  python3 - "${SIGNAL_PORT}" "${RELAY_PORT}" "${TLS_MODE:-off}" <<'PY'
import json, ssl, sys, time, urllib.request

signal_port = int(sys.argv[1])
relay_port = int(sys.argv[2])
tls_mode = sys.argv[3].strip().lower()
scheme = "https" if tls_mode == "custom" else "http"
ctx = ssl._create_unverified_context() if scheme == "https" else None
fps = {}

for name, port in [("signal", signal_port), ("relay", relay_port)]:
    ready = False
    for _ in range(40):
        try:
            with urllib.request.urlopen(f"{scheme}://127.0.0.1:{port}/readyz", timeout=2, context=ctx) as resp:
                if resp.status == 200:
                    ready = True
                    break
        except Exception:
            time.sleep(0.5)
    if not ready:
        raise SystemExit(f"ERROR: {name} on port {port} did not become ready")

    for path in ("/healthz", "/readyz", "/info"):
        url = f"{scheme}://127.0.0.1:{port}{path}"
        with urllib.request.urlopen(url, timeout=5, context=ctx) as resp:
            body = resp.read().decode("utf-8").strip()
            if resp.status != 200:
                raise SystemExit(f"ERROR: {url} returned HTTP {resp.status}")
            print(f"{name} {path}: {resp.status} {body}")
            if path == "/info":
                fps[name] = json.loads(body).get("voucher_key_fingerprint", "")

if not fps.get("signal") or fps["signal"] != fps.get("relay"):
    raise SystemExit(f"ERROR: voucher_key_fingerprint mismatch: {fps}")
print(f"OK: signal & relay share voucher_key_fingerprint={fps['signal']}")
PY
}

rotate_keys() {
  local keys_dir="${KEYS_DIR:-${INSTALL_DIR}/keys}"
  local backup_dir="${keys_dir}/backup-$(date -u +%Y%m%dT%H%M%SZ)"
  mkdir -p "${backup_dir}"
  if [[ -f "${keys_dir}/voucher_signing.key" ]]; then
    cp "${keys_dir}/voucher_signing.key" "${backup_dir}/"
  fi
  if [[ -f "${keys_dir}/voucher_verify.pub" ]]; then
    cp "${keys_dir}/voucher_verify.pub" "${backup_dir}/"
  fi

  local tmp_keys
  tmp_keys="$(mktemp -d)"
  trap 'rm -rf "${tmp_keys}"' RETURN
  if [[ "${RUNTIME}" == "docker" && "$(id -u)" -eq 0 ]]; then
    chown 10001:10001 "${tmp_keys}"
  fi

  if [[ -x "${INSTALL_DIR}/bin/signal" ]]; then
    "${INSTALL_DIR}/bin/signal" -gen-keys "${tmp_keys}" >/dev/null
  elif command -v novadesk-signal >/dev/null 2>&1; then
    novadesk-signal -gen-keys "${tmp_keys}" >/dev/null
  elif [[ "${RUNTIME}" == "docker" ]]; then
    docker run --rm --entrypoint /usr/local/bin/signal -v "${tmp_keys}:/out" "${SIGNAL_IMAGE}" -gen-keys /out >/dev/null
  else
    echo "ERROR: no signal binary or image available to generate replacement keys." >&2
    exit 1
  fi

  cp "${tmp_keys}/voucher_signing.key" "${keys_dir}/voucher_signing.key"
  cp "${tmp_keys}/voucher_verify.pub" "${keys_dir}/voucher_verify.pub"
  chmod 0600 "${keys_dir}/voucher_signing.key"
  chmod 0644 "${keys_dir}/voucher_verify.pub"
  if id -u novadesk >/dev/null 2>&1 && [[ "${RUNTIME}" == "systemd" ]]; then
    chown novadesk:novadesk "${keys_dir}/voucher_signing.key" "${keys_dir}/voucher_verify.pub"
  elif [[ "${RUNTIME}" == "docker" && "$(id -u)" -eq 0 ]]; then
    chown 10001:10001 "${keys_dir}/voucher_signing.key" "${keys_dir}/voucher_verify.pub"
  fi
  echo "Rotated keys (previous keys backed up to ${backup_dir}). Restarting services..."
}

case "${CMD}" in
  status)
    case "${RUNTIME}" in
      docker) compose_cmd ps ;;
      systemd) systemctl status novadesk-signal novadesk-relay --no-pager ;;
      binary)
        for svc in signal relay; do
          pid_file="${INSTALL_DIR}/run/${svc}.pid"
          if [[ -f "${pid_file}" ]] && kill -0 "$(cat "${pid_file}")" 2>/dev/null; then
            echo "${svc}: running (pid $(cat "${pid_file}"))"
          else
            echo "${svc}: stopped"
          fi
        done
        ;;
    esac
    ;;
  logs)
    case "${RUNTIME}" in
      docker)
        if [[ -n "${SUB_ARG}" ]]; then
          compose_cmd logs -n 100 "${SUB_ARG}"
        else
          compose_cmd logs -n 100
        fi
        ;;
      systemd)
        if [[ -n "${SUB_ARG}" ]]; then
          journalctl -u "novadesk-${SUB_ARG}" -n 100 --no-pager
        else
          journalctl -u novadesk-signal -u novadesk-relay -n 100 --no-pager
        fi
        ;;
      binary)
        tail -n 100 "${INSTALL_DIR}/logs/"*.log
        ;;
    esac
    ;;
  restart)
    case "${RUNTIME}" in
      docker) compose_cmd restart ;;
      systemd) systemctl restart novadesk-signal novadesk-relay ;;
      binary)
        "${INSTALL_DIR}/stop.sh"
        "${INSTALL_DIR}/start.sh"
        ;;
    esac
    check_endpoints
    ;;
  doctor)
    check_endpoints
    ;;
  rotate-keys)
    rotate_keys
    case "${RUNTIME}" in
      docker) compose_cmd restart signal relay ;;
      systemd) systemctl restart novadesk-signal novadesk-relay ;;
      binary)
        "${INSTALL_DIR}/stop.sh"
        "${INSTALL_DIR}/start.sh"
        ;;
    esac
    check_endpoints
    ;;
  uninstall)
    case "${RUNTIME}" in
      docker) compose_cmd down --remove-orphans ;;
      systemd)
        systemctl disable --now novadesk-signal novadesk-relay || true
        rm -f /etc/systemd/system/novadesk-signal.service /etc/systemd/system/novadesk-relay.service
        systemctl daemon-reload
        ;;
      binary)
        if [[ -x "${INSTALL_DIR}/stop.sh" ]]; then
          "${INSTALL_DIR}/stop.sh"
        fi
        ;;
    esac
    echo "NovaDesk services stopped/removed. Config and keys remain under ${INSTALL_DIR} / ${KEYS_DIR:-${INSTALL_DIR}/keys}."
    ;;
  help|*)
    cat <<'EOF'
Usage: novadesk-ctl [--config <install.conf>] <command>

Commands:
  status        Show service status
  logs [svc]    Show recent logs (optional service: signal or relay)
  restart       Restart signal and relay services and verify health
  doctor        Check /healthz, /readyz, /info and Ed25519 key fingerprint parity
  rotate-keys   Generate new Ed25519 voucher keys (with backup) and restart services
  uninstall     Stop and disable NovaDesk services
EOF
    ;;
esac
