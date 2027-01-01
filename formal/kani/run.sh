#!/usr/bin/env bash
# Runs every Kani proof. The proofs are in crates/*/tests/kani/.
set -euo pipefail
cd "$(dirname "$0")/../.."
version=0.69.0
if [[ "$(cargo kani --version 2>/dev/null)" != *"$version"* ]]; then
  echo "Kani $version is needed:" >&2
  echo "  cargo install --locked kani-verifier --version $version && cargo kani setup" >&2
  exit 1
fi
cargo kani -p hoppin-core -p hoppin-csv -p hoppin-excel -p hoppin-engine \
  -j "${KANI_JOBS:-2}" --output-format terse
