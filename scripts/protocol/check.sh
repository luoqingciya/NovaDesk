#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
PROTOC_GEN_GO_VERSION="v1.36.6"

if ! command -v protoc-gen-go >/dev/null 2>&1; then
  GOPATH_BIN="$(go env GOPATH)/bin"
  export PATH="${GOPATH_BIN}:${PATH}"
  if ! command -v protoc-gen-go >/dev/null 2>&1; then
    go install "google.golang.org/protobuf/cmd/protoc-gen-go@${PROTOC_GEN_GO_VERSION}"
  fi
fi

(
  cd "${ROOT_DIR}/client"
  cargo build --quiet -p novadesk-protocol --bin novadesk-protoc --bin novadesk-proto-tool
)

PROTOC_BIN="${ROOT_DIR}/client/target/debug/novadesk-protoc"
PROTO_TOOL="${ROOT_DIR}/client/target/debug/novadesk-proto-tool"

TMP_DIR="$(mktemp -d)"
trap 'rm -rf "${TMP_DIR}"' EXIT

"${PROTOC_BIN}" \
  -I "${ROOT_DIR}/protocol" \
  --go_out="${TMP_DIR}" \
  --go_opt=paths=source_relative \
  --go_opt=Mnovadesk/v1/signaling.proto=github.com/luoqingciya/NovaDesk/server/internal/protocol/v1 \
  "${ROOT_DIR}/protocol/novadesk/v1/signaling.proto"

GENERATED_GO="${TMP_DIR}/novadesk/v1/signaling.pb.go"
CHECKED_IN_GO="${ROOT_DIR}/server/internal/protocol/v1/signaling.pb.go"

if [ ! -f "${CHECKED_IN_GO}" ]; then
  echo "Missing generated file: ${CHECKED_IN_GO}" >&2
  exit 1
fi

diff -u "${CHECKED_IN_GO}" "${GENERATED_GO}"

"${PROTO_TOOL}" verify-fixtures "${ROOT_DIR}/protocol/fixtures"

(
  cd "${ROOT_DIR}/client"
  cargo test --quiet -p novadesk-protocol
)

(
  cd "${ROOT_DIR}/server"
  go test -v ./internal/protocol/...
)

echo "Protocol drift check and cross-language fixture verification passed."
