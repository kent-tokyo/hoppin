#!/usr/bin/env bash
# CSV benchmarks: generate CJK sales files and time `hoppin inspect` /
# `hoppin convert` (wall time and peak memory, via benchmarks/measure.py).
#
#   benchmarks/run.sh [ROWS]        default 1000000
#
# Results go to benchmarks/results/<date>-<host>.md. Apache Hop numbers are
# measured separately on the baseline machine (Mac M4 / 16 GB) with the same
# files; see benchmarks/csv-hop-2026-12-16.md.
set -euo pipefail
cd "$(dirname "$0")/.."
ROWS="${1:-1000000}"
WORK="${TMPDIR:-/tmp}/hoppin-bench"
mkdir -p "$WORK" benchmarks/results

cargo build --release -q -p hoppin
cargo build --release -q -p hoppin-csv --example gen_sales
BIN=target/release/hoppin
GEN=target/release/examples/gen_sales

measure() { # label, command...
  local label="$1"; shift
  local r
  r=$(python3 benchmarks/measure.py "$@")
  IFS=$'\t' read -r t m code <<<"$r"
  # convert exits with 2 when rows were rejected; anything else is a failure.
  if [[ "$code" != 0 && "$code" != 2 ]]; then echo "failed: $*" >&2; exit 1; fi
  printf '| %s | %s | %s |\n' "$label" "$t" "$m"
}

OUT="benchmarks/results/$(date +%Y-%m-%d)-$(hostname -s).md"
{
  echo "# CSV benchmark, $ROWS rows, $(date +%Y-%m-%d)"
  echo
  echo "Machine: $(uname -sm), $(getconf _NPROCESSORS_ONLN) CPUs. hoppin $($BIN --version | cut -d' ' -f2)."
  echo
  echo "| Task | Time | Peak memory |"
  echo "|---|---:|---:|"
  for enc in utf-8 cp932 gb18030; do
    f="$WORK/sales_${ROWS}.${enc}.csv"
    [[ -f "$f" ]] || "$GEN" "$ROWS" "$enc" "$f" 2>/dev/null
    size=$(du -h "$f" | cut -f1)
    measure "inspect $enc ($size)" "$BIN" inspect "$f"
    measure "convert $enc → utf-8" "$BIN" convert "$f" "$WORK/out.csv"
  done
} | tee "$OUT"
echo "saved $OUT"
