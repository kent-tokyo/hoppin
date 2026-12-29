#!/usr/bin/env bash
set -euo pipefail
root=$(cd "$(dirname "$0")/../.." && pwd)
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
cd "$root/formal/upsert"
lean -o "$tmp/Upsert.olean" Upsert.lean
cd "$root"
HOPPIN_UPSERT_CASES="$tmp/cases.txt" \
  cargo test -p hoppin-db --test upsert_model
(cd "$root/formal/upsert" && LEAN_PATH="$tmp" lean --run Check.lean "$tmp/cases.txt")
