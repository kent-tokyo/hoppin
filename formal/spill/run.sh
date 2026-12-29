#!/usr/bin/env bash
set -euo pipefail
root=$(cd "$(dirname "$0")/../.." && pwd)
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
cd "$root/formal/spill"
lean -o "$tmp/Spill.olean" Spill.lean
cd "$root"
HOPPIN_SPILL_CASES="$tmp/cases.txt" \
  cargo test -p hoppin-engine --lib spill_cases
(cd "$root/formal/spill" && LEAN_PATH="$tmp" lean --run Check.lean "$tmp/cases.txt")
# Values the model leaves out: floats, decimals and text keys.
cargo test -p hoppin-engine --lib groups_on_disk
