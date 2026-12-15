#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
OUT_DIR="${1:-${ROOT_DIR}/deploy/docker/keys}"

mkdir -p "${OUT_DIR}"
ABS_OUT="$(cd "${OUT_DIR}" && pwd)"

SUMMARY="$(
  cd "${ROOT_DIR}/server"
  go run ./cmd/signal -gen-keys "${ABS_OUT}"
)"

echo "Generated NovaDesk voucher Ed25519 keypair:"
echo "  ${SUMMARY}"
echo ""
echo "Store ${ABS_OUT}/voucher_signing.key strictly on the signal node (mode 0600)."
echo "Distribute ${ABS_OUT}/voucher_verify.pub (public verify key only) to relay nodes."
