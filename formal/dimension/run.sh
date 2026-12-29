#!/usr/bin/env bash
set -euo pipefail
root=$(cd "$(dirname "$0")/../.." && pwd)
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
cd "$root/formal/dimension"
lean -o "$tmp/Dimension.olean" Dimension.lean
cd "$root"
HOPPIN_DIMENSION_CASES="$tmp/cases.txt" \
  cargo test -p hoppin-engine --lib dimension_cases
(cd "$root/formal/dimension" && LEAN_PATH="$tmp" lean --run Check.lean "$tmp/cases.txt")
