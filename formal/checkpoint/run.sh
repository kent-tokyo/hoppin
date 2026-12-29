#!/usr/bin/env bash
set -euo pipefail
root=$(cd "$(dirname "$0")/../.." && pwd)
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
cd "$root/formal/checkpoint"
lean -o "$tmp/Checkpoint.olean" Checkpoint.lean
cd "$root"
HOPPIN_CHECKPOINT_CASES="$tmp/cases.txt" \
  cargo test -p hoppin-engine --lib checkpoint_cases
(cd "$root/formal/checkpoint" && LEAN_PATH="$tmp" lean --run Check.lean "$tmp/cases.txt")
# The proofs are about the model; this runs the SQL it writes on a database.
HOPPIN_CHECKPOINT_SEEDS="${HOPPIN_CHECKPOINT_SEEDS:-20}" \
  cargo test -p hoppin --test checkpoint_matrix
