#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"

(
  cd "${ROOT_DIR}/client"
  cargo build --quiet -p novadesk-protocol --bin novadesk-proto-tool
)

PROTO_TOOL="${ROOT_DIR}/client/target/debug/novadesk-proto-tool"

SAMPLES=(
  "hello_v1"
  "hello_ack_v1"
  "register_request_linux"
  "register_response_ok"
  "heartbeat_request"
  "heartbeat_response"
  "call_request_control"
  "call_response_accept_view"
  "session_end_revoked"
  "error_notice_offline"
  "relay_grant_host"
  "relay_auth_request_host"
  "relay_auth_response_paired"
  "candidate_offer_host"
)

for sample in "${SAMPLES[@]}"; do
  echo "Rust -> Go: ${sample}"
  "${PROTO_TOOL}" encode-sample "${sample}" | (cd "${ROOT_DIR}/server" && go run ./cmd/protointerop decode-stdin)
  echo "Go -> Rust: ${sample}"
  (cd "${ROOT_DIR}/server" && go run ./cmd/protointerop encode-sample "${sample}") | "${PROTO_TOOL}" decode-stdin
done

echo "Rust <-> Go live protobuf interop passed for ${#SAMPLES[@]} message types."
