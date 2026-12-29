#!/usr/bin/env bash
set -euo pipefail
root=$(cd "$(dirname "$0")/../.." && pwd)
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
cd "$root/formal/csv"
lean -o "$tmp/Csv.olean" Csv.lean
cd "$root"
HOPPIN_CSV_CASES="$tmp/cases.txt" \
  cargo test -p hoppin-csv --lib roundtrip_cases
(cd "$root/formal/csv" && LEAN_PATH="$tmp" lean --run Check.lean "$tmp/cases.txt")
