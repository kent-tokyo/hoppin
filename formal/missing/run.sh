#!/usr/bin/env bash
set -euo pipefail
root=$(cd "$(dirname "$0")/../.." && pwd)
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
cd "$root/formal/missing"
lean -o "$tmp/Missing.olean" Missing.lean
cd "$root"
HOPPIN_MISSING_CASES="$tmp/cases.txt" cargo test -p hoppin --bin hoppin missing_policy_matrix
(cd "$root/formal/missing" && LEAN_PATH="$tmp" lean --run Check.lean "$tmp/cases.txt")
