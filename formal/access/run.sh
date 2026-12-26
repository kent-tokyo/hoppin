#!/usr/bin/env bash
set -euo pipefail
root=$(cd "$(dirname "$0")/../.." && pwd)
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
cd "$root/formal/access"
lean -o "$tmp/Access.olean" Access.lean
cd "$root"
HOPPIN_ACCESS_CASES="$tmp/roles.txt" HOPPIN_FOLDER_CASES="$tmp/folders.txt" \
  cargo test -p hoppin-server --lib access_matrix
(cd "$root/formal/access" && LEAN_PATH="$tmp" lean --run Check.lean "$tmp/roles.txt" "$tmp/folders.txt")
