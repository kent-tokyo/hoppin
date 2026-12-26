#!/usr/bin/env bash
set -euo pipefail
root=$(cd "$(dirname "$0")/../.." && pwd)
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
cd "$root/formal/rounding"
lean -o "$tmp/Rounding.olean" Rounding.lean
cd "$root"
HOPPIN_ROUNDING_CASES="$tmp/cases.txt" \
  cargo test -p hoppin-engine --lib rounding_matrix
(cd "$root/formal/rounding" && LEAN_PATH="$tmp" lean --run Check.lean "$tmp/cases.txt")
