#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/../.."
seconds="${1:-120}"
[[ "$seconds" =~ ^[1-9][0-9]{0,4}$ ]] || { echo "Expected duration in seconds (1-99999)" >&2; exit 2; }
tmp="$(mktemp -d)"
pids=()
cleanup() {
  for pid in "${pids[@]}"; do
    kill "$pid" 2>/dev/null || true
    wait "$pid" 2>/dev/null || true
  done
  rm -rf "$tmp"
}
trap cleanup EXIT
binary="$(
  cd client
  cargo build --release -p novadesk-transport --bin novadesk-relay-soak --message-format=json |
    python3 -c 'import json, sys
for line in sys.stdin:
    obj = json.loads(line)
    if obj.get("executable") and obj["target"]["name"] == "novadesk-relay-soak":
        print(obj["executable"])
    if obj.get("reason") == "compiler-message":
        print(obj["message"]["rendered"], file=sys.stderr)'
)"
test -x "$binary"
(cd server && go build -o "$tmp/signal" ./cmd/signal && go build -o "$tmp/relay" ./cmd/relay)
"$tmp/signal" -gen-keys "$tmp/keys" >&2
NOVADESK_LISTEN_ADDR=127.0.0.1:18105 NOVADESK_VOUCHER_VERIFY_KEY_FILE="$tmp/keys/voucher_verify.pub" \
  "$tmp/relay" >"$tmp/relay.log" 2>&1 &
pids+=("$!")
NOVADESK_LISTEN_ADDR=127.0.0.1:18106 NOVADESK_LEASE_TTL=12s \
  NOVADESK_RELAY_PUBLIC_URL=ws://127.0.0.1:18105/ws/relay/v1 \
  NOVADESK_VOUCHER_SIGNING_KEY_FILE="$tmp/keys/voucher_signing.key" \
  "$tmp/signal" >"$tmp/signal.log" 2>&1 &
pids+=("$!")
for port in 18105 18106; do
  curl -fsS --retry 5 --retry-connrefused --retry-delay 1 --max-time 3 "http://127.0.0.1:$port/healthz" >/dev/null
done
for pid in "${pids[@]}"; do kill -0 "$pid"; done
python3 scripts/e2e/monitor-relay.py "$binary" "$seconds" "${pids[@]}"
