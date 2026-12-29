#!/usr/bin/env bash
set -euo pipefail
root=$(cd "$(dirname "$0")/../.." && pwd)
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
cd "$root/formal/decimal"
lean -o "$tmp/Decimal.olean" Decimal.lean
cd "$root"
HOPPIN_DECIMAL_CASES="$tmp/cases.txt" \
  cargo test -p hoppin-engine --lib decimal_cases
(cd "$root/formal/decimal" && LEAN_PATH="$tmp" lean --run Check.lean "$tmp/cases.txt")
