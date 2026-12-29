#!/usr/bin/env bash
set -euo pipefail
root=$(cd "$(dirname "$0")/../.." && pwd)
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
cd "$root/formal/keys"
lean -o "$tmp/Keys.olean" Keys.lean
cd "$root"
HOPPIN_KEY_CASES="$tmp/cases.txt" \
  cargo test -p hoppin-engine --lib key_cases
(cd "$root/formal/keys" && LEAN_PATH="$tmp" lean --run Check.lean "$tmp/cases.txt")
