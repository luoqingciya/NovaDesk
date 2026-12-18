#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
VERSION="0.1.0-Alpha.10"
HOST_ARCH="$(uname -m)"
case "${HOST_ARCH}" in
  x86_64|amd64) ARCH="amd64" ;;
  aarch64|arm64) ARCH="arm64" ;;
  *) ARCH="amd64" ;;
esac
OUTPUT_DIR="${ROOT_DIR}/dist-server"
WITH_DOCKER_IMAGES="false"

while [[ $# -gt 0 ]]; do
  case "$1" in
    --version) VERSION="$2"; shift 2 ;;
    --arch) ARCH="$2"; shift 2 ;;
    --output-dir) OUTPUT_DIR="$2"; shift 2 ;;
    --with-docker-images) WITH_DOCKER_IMAGES="true"; shift ;;
    *) echo "Unknown option: $1" >&2; exit 1 ;;
  esac
done

CLEAN_VERSION="${VERSION#v}"
BUNDLE_NAME="NovaDesk-server-offline-${CLEAN_VERSION}-linux-${ARCH}"
STAGE_PARENT="$(mktemp -d)"
STAGE_DIR="${STAGE_PARENT}/${BUNDLE_NAME}"
trap 'rm -rf "${STAGE_PARENT}"' EXIT

mkdir -p "${STAGE_DIR}/bin" "${STAGE_DIR}/docker" "${STAGE_DIR}/systemd" "${OUTPUT_DIR}"

echo "Building static Go binaries (${CLEAN_VERSION}, linux/${ARCH})..."
(
  cd "${ROOT_DIR}/server"
  CGO_ENABLED=0 GOOS=linux GOARCH="${ARCH}" go build -trimpath -ldflags="-s -w" -o "${STAGE_DIR}/bin/signal" ./cmd/signal
  CGO_ENABLED=0 GOOS=linux GOARCH="${ARCH}" go build -trimpath -ldflags="-s -w" -o "${STAGE_DIR}/bin/relay" ./cmd/relay
)

cp "${ROOT_DIR}/deploy/scripts/novadesk-ctl.sh" "${STAGE_DIR}/bin/novadesk-ctl"
chmod +x "${STAGE_DIR}/bin/novadesk-ctl"
cp "${ROOT_DIR}/deploy/docker/compose.offline.yaml" "${STAGE_DIR}/docker/compose.offline.yaml"
cp "${ROOT_DIR}/deploy/docker/compose.tls.yaml" "${STAGE_DIR}/docker/compose.tls.yaml"
cp "${ROOT_DIR}/deploy/docker/compose.tls-custom.yaml" "${STAGE_DIR}/docker/compose.tls-custom.yaml"
cp "${ROOT_DIR}/deploy/docker/Caddyfile.template" "${STAGE_DIR}/docker/Caddyfile.template"
cp "${ROOT_DIR}/deploy/systemd/novadesk-signal.service" "${STAGE_DIR}/systemd/novadesk-signal.service"
cp "${ROOT_DIR}/deploy/systemd/novadesk-relay.service" "${STAGE_DIR}/systemd/novadesk-relay.service"
cp "${ROOT_DIR}/deploy/systemd/server.env.example" "${STAGE_DIR}/systemd/server.env.example"
cp "${ROOT_DIR}/deploy/offline/install-offline.sh" "${STAGE_DIR}/install-offline.sh"
chmod +x "${STAGE_DIR}/install-offline.sh"

if [[ "${WITH_DOCKER_IMAGES}" == "true" ]]; then
  mkdir -p "${STAGE_DIR}/images"
  docker build -f "${ROOT_DIR}/server/Dockerfile" --target signal -t "novadesk-signal:${CLEAN_VERSION}" "${ROOT_DIR}/server"
  docker build -f "${ROOT_DIR}/server/Dockerfile" --target relay -t "novadesk-relay:${CLEAN_VERSION}" "${ROOT_DIR}/server"
  docker save "novadesk-signal:${CLEAN_VERSION}" "novadesk-relay:${CLEAN_VERSION}" | gzip -n > "${STAGE_DIR}/images/novadesk-images.tar.gz"
fi

python3 - "${STAGE_DIR}" "${VERSION}" "${ARCH}" <<'PY'
import datetime, json, pathlib, sys
stage = pathlib.Path(sys.argv[1])
manifest = {
    "version": sys.argv[2],
    "arch": sys.argv[3],
    "generated_at": datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
    "files": sorted(
        p.relative_to(stage).as_posix()
        for p in stage.rglob("*")
        if p.is_file() and p.name not in {"SHA256SUMS.txt", "MANIFEST.json"}
    ),
}
(stage / "MANIFEST.json").write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8")
PY

(
  cd "${STAGE_DIR}"
  find . -type f ! -name 'SHA256SUMS.txt' | sed 's|^\./||' | sort | xargs sha256sum > SHA256SUMS.txt
)

ARCHIVE_PATH="${OUTPUT_DIR}/${BUNDLE_NAME}.tar.gz"
tar -C "${STAGE_PARENT}" -czf "${ARCHIVE_PATH}" "${BUNDLE_NAME}"
(
  cd "${OUTPUT_DIR}"
  sha256sum "${BUNDLE_NAME}.tar.gz" > "${BUNDLE_NAME}.tar.gz.sha256"
)
echo "Built offline deployment bundle: ${ARCHIVE_PATH}"
