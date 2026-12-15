#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
PROTOC_GEN_GO_VERSION="v1.36.6"

if ! command -v protoc-gen-go >/dev/null 2>&1; then
  GOPATH_BIN="$(go env GOPATH)/bin"
  export PATH="${GOPATH_BIN}:${PATH}"
  if ! command -v protoc-gen-go >/dev/null 2>&1; then
    echo "Installing protoc-gen-go@${PROTOC_GEN_GO_VERSION}..."
    go install "google.golang.org/protobuf/cmd/protoc-gen-go@${PROTOC_GEN_GO_VERSION}"
  fi
fi

mkdir -p "${ROOT_DIR}/server/internal/protocol/v1"

(
  cd "${ROOT_DIR}/client"
  cargo build --quiet -p novadesk-protocol --bin novadesk-protoc --bin novadesk-proto-tool
)

PROTOC_BIN="${ROOT_DIR}/client/target/debug/novadesk-protoc"
PROTO_TOOL="${ROOT_DIR}/client/target/debug/novadesk-proto-tool"

"${PROTOC_BIN}" \
  -I "${ROOT_DIR}/protocol" \
  --go_out="${ROOT_DIR}/server/internal/protocol/v1" \
  --go_opt=paths=source_relative \
  --go_opt=Mnovadesk/v1/signaling.proto=github.com/luoqingciya/NovaDesk/server/internal/protocol/v1 \
  "${ROOT_DIR}/protocol/novadesk/v1/signaling.proto"

# protoc --go_out with paths=source_relative outputs under novadesk/v1/signaling.pb.go; normalize to v1/signaling.pb.go
if [ -f "${ROOT_DIR}/server/internal/protocol/v1/novadesk/v1/signaling.pb.go" ]; then
  mv "${ROOT_DIR}/server/internal/protocol/v1/novadesk/v1/signaling.pb.go" "${ROOT_DIR}/server/internal/protocol/v1/signaling.pb.go"
  rmdir -p "${ROOT_DIR}/server/internal/protocol/v1/novadesk/v1" 2>/dev/null || true
fi

"${PROTO_TOOL}" generate-fixtures "${ROOT_DIR}/protocol/fixtures"
echo "Generated Go protobuf bindings and protocol fixtures."
