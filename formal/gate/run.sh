#!/usr/bin/env bash
set -euo pipefail
root=$(cd "$(dirname "$0")/../.." && pwd)
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
cd "$root/formal/gate"
lean -o "$tmp/Gate.olean" Gate.lean
cd "$root"
HOPPIN_GATE_CASES="$tmp/cases.txt" \
  cargo test -p hoppin-engine --lib gate_cases
(cd "$root/formal/gate" && LEAN_PATH="$tmp" lean --run Check.lean "$tmp/cases.txt")
