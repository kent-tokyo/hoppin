#!/usr/bin/env bash
# Check the Quint models, check that each broken design is caught, and replay
# traces of the models on the hoppin command. Needs Node.js 18+, Java 17+ and
# Rust. `run.sh models` or `run.sh replay` runs only that part, and
# `run.sh replay atomic` only the replay of that model.
set -euo pipefail
cd "$(dirname "$0")"
root=$(cd ../.. && pwd)
part=${1:-all}
only=${2:-}
cache=${XDG_CACHE_HOME:-$HOME/.cache}/hoppin
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

# mutations.py runs this once for every bug: install only when needed.
if [ ! tool/node_modules/.package-lock.json -nt tool/package-lock.json ]; then
  npm ci --prefix tool --ignore-scripts --no-audit --no-fund --loglevel=error >&2
fi
quint=$PWD/tool/node_modules/.bin/quint
for spec in *.qnt; do "$quint" typecheck "$spec"; done

models() {
  # TLC comes with Apalache. Quint would download it without a check.
  local version=0.62.4
  local sha256=8ac8488422c30d552735bae11b92a2d014d8e02e8608702acc08f9a2d8a9abb2
  local dist=$cache/quint/apalache-dist-$version
  if [ ! -f "$dist/$sha256" ]; then
    rm -rf "$dist"
    mkdir -p "$dist"
    curl -fsSL -o "$work/apalache.tgz" \
      "https://github.com/apalache-mc/apalache/releases/download/v$version/apalache.tgz"
    echo "$sha256  $work/apalache.tgz" | sha256sum -c --quiet -
    tar -xzf "$work/apalache.tgz" -C "$dist"
    touch "$dist/$sha256"
  fi
  export QUINT_HOME=$cache/quint

  # cases.txt: model, module, what is checked, and "pass" or "violation".
  local failed=0 port=8830 spec module property expect
  check() {
    local spec=$1 module=$2 property=$3 expect=$4 port=$5 found
    local args=(--no-invariant --temporal "$property")
    [ "$property" = eventually_all ] || args=(--invariants ${property//,/ })
    local log=$work/$module-$property.log
    # Apalache writes _apalache-out into the current directory.
    mkdir "$work/$module-$property"
    (cd "$work/$module-$property" && "$quint" verify "$work/$spec.qnt" --main "$module" \
      --backend tlc --server-endpoint "localhost:$port" --verbosity 1 \
      "${args[@]}") >"$log" 2>&1 && found=pass || found=error
    if grep -q '\[violation\]' "$log"; then found=violation; fi
    if [ "$found" = "$expect" ]; then
      echo "ok   $module: $property -> $expect"
    else
      echo "FAIL $module: $property: expected $expect, got $found"
      tail -40 "$log"
      return 1
    fi
  }
  cp ./*.qnt "$work/"
  local pids=()
  while read -r spec module property expect; do
    case $spec in '' | '#'*) continue ;; esac
    check "$spec" "$module" "$property" "$expect" "$port" &
    pids+=($!)
    port=$((port + 1))
    if [ ${#pids[@]} -ge 3 ]; then
      wait "${pids[0]}" || failed=1
      pids=("${pids[@]:1}")
    fi
  done <cases.txt
  for pid in "${pids[@]}"; do wait "$pid" || failed=1; done
  return $failed
}

replay() {
  # Quint Connect calls `quint` from PATH. The TypeScript simulator is part of
  # the npm package; the default one is a separate download without a check.
  mkdir "$work/bin"
  printf '#!/bin/sh\ncommand=$1\nshift\nexec "%s" "$command" "$@" --backend typescript\n' \
    "$quint" >"$work/bin/quint"
  chmod +x "$work/bin/quint"
  (cd "$root" && cargo build --locked -p hoppin --features fault-injection)
  local tests=(--tests)
  [ -z "$only" ] || tests=(--test "$only")
  local target=${CARGO_TARGET_DIR:-$root/target}
  # The same traces every time; another seed gives other traces.
  (cd replay && PATH="$work/bin:$PATH" HOPPIN_BIN="$target/debug/hoppin" \
    QUINT_SEED="${QUINT_SEED:-1}" QUINT_VERBOSE="${QUINT_VERBOSE:-0}" \
    cargo test --locked --no-fail-fast "${tests[@]}" -- --nocapture)
}

case $part in
  all) models && replay ;;
  models | replay) "$part" ;;
  *) echo "usage: run.sh [models|replay [recovery|atomic|corrections]]" >&2; exit 2 ;;
esac
