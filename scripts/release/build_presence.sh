#!/usr/bin/env bash
set -euo pipefail
root=$(cd "$(dirname "$0")/../.." && pwd)
exec python3 "$root/scripts/release/presence.py" --archives "${1:-$root/client/target/presence}"
