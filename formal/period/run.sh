#!/usr/bin/env bash
set -euo pipefail
root=$(cd "$(dirname "$0")/../.." && pwd)
cases=$(mktemp)
trap 'rm -f "$cases"' EXIT
cd "$root/formal/period"
lean Period.lean
cd "$root"
cargo run --quiet -p hoppin-core --example period_formal_cases > "$cases"
(cd "$root/formal/period" && lean --run Check.lean "$cases")
cargo test -p hoppin-core --test period_ranges
