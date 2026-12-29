#!/usr/bin/env bash
set -euo pipefail
root=$(cd "$(dirname "$0")/../.." && pwd)
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
cd "$root/formal/join"
lean -o "$tmp/Join.olean" Join.lean
cd "$root"
HOPPIN_JOIN_CASES="$tmp/cases.txt" \
  cargo test -p hoppin-engine --lib join_cases
(cd "$root/formal/join" && LEAN_PATH="$tmp" lean --run Check.lean "$tmp/cases.txt")
