#!/usr/bin/env bash
set -euo pipefail
root=$(cd "$(dirname "$0")/../.." && pwd)
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
cd "$root/formal/replace"
lean -o "$tmp/Replace.olean" Replace.lean
cd "$root"
HOPPIN_REPLACE_CASES="$tmp/cases.txt" cargo test -p hoppin-db --test live formal_replace_multiset_and_rerun
(cd "$root/formal/replace" && LEAN_PATH="$tmp" lean --run Check.lean "$tmp/cases.txt")
