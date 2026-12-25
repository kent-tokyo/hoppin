#!/usr/bin/env bash
# Model check every TLA+ spec, and check that each deliberately broken design
# (BUG = "...") is caught. Needs Java 11+. Pass spec names to check only those.
set -euo pipefail
cd "$(dirname "$0")"
version=v1.7.4
sha256=936a262061c914694dfd669a543be24573c45d5aa0ff20a8b96b23d01e050e88
jar=${TLA2TOOLS_JAR:-${XDG_CACHE_HOME:-$HOME/.cache}/hoppin/tla2tools-$version.jar}
if [ ! -f "$jar" ]; then
  mkdir -p "$(dirname "$jar")"
  curl -fsSL -o "$jar.part" "https://github.com/tlaplus/tlaplus/releases/download/$version/tla2tools.jar"
  mv "$jar.part" "$jar"
fi
echo "$sha256  $jar" | sha256sum -c --quiet -
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

# cases.txt: spec, expected result ("pass" or what must be violated), and the
# constants of that case as NAME=VALUE.
failed=0
while read -r spec expect constants; do
  case $spec in '' | '#'*) continue ;; esac
  if [ $# -gt 0 ] && [[ " $* " != *" $spec "* ]]; then continue; fi
  rm -rf "${work:?}/case"
  mkdir "$work/case"
  cp "$spec.tla" "$spec.cfg" "$work/case/"
  for kv in $constants; do
    sed -i.bak "s|@${kv%%=*}@|${kv#*=}|" "$work/case/$spec.cfg"
  done
  status=0
  (cd "$work/case" && java -XX:+UseParallelGC -cp "$jar" tlc2.TLC -workers auto "$spec") \
    >"$work/log" 2>&1 || status=$?
  if [ "$expect" = pass ]; then
    [ "$status" = 0 ] && ok=1 || ok=0
  else
    # 11: deadlock, 12: safety violation, 13: liveness violation.
    case $status in 11 | 12 | 13) ok=1 ;; *) ok=0 ;; esac
    [ "$expect" = deadlock ] || grep -q "$expect" "$work/log" || ok=0
  fi
  if [ $ok = 1 ]; then
    states=$(grep -o '[0-9,]* distinct states found' "$work/log" | tail -1 || true)
    echo "ok   $spec $constants -> $expect ($states)"
  else
    echo "FAIL $spec $constants: expected $expect, exit $status"
    tail -60 "$work/log"
    failed=1
  fi
done <cases.txt
exit $failed
