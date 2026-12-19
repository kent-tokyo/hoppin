#!/usr/bin/env bash
set -euo pipefail
: "${HOP_HOME:?}" "${HOP_JAVA_HOME:?}" "${HOP_PROJECT:?}" "${HOP_JDBC_DIR:?}"
: "${BENCH_INPUT:?}" "${BENCH_SCHEMA:?}" "${BENCH_STAGE_TABLE:?}" "${BENCH_TARGET_TABLE:?}"
: "${BENCH_ROWS:?}" "${BENCH_SUM:?}" "${BENCH_HISTORY_TABLE:?}" "${BENCH_JAVA_CLASSES:?}" "${BENCH_JDBC_JAR:?}"
script_dir=$(cd "$(dirname "$0")" && pwd)
stage_table="${BENCH_SCHEMA}.${BENCH_STAGE_TABLE}"
java_args=(--add-opens=java.base/java.nio=ALL-UNNAMED -cp "${BENCH_JAVA_CLASSES}:${BENCH_JDBC_JAR}" HopReplace)
case "${1:-}" in
  run)
    HOP_SHARED_JDBC_FOLDERS="$HOP_JDBC_DIR" "$HOP_HOME/hop-run.sh" --in-memory \
      "--project-locations=bench=$HOP_PROJECT" --project=bench --runconfig=local \
      "--file=$script_dir/hop-staging.hpl" \
      "--parameters=BENCH_INPUT=$BENCH_INPUT,BENCH_SCHEMA=$BENCH_SCHEMA,BENCH_STAGE_TABLE=$BENCH_STAGE_TABLE" --level=ERROR
    "$HOP_JAVA_HOME/bin/java" "${java_args[@]}" "$stage_table" "$BENCH_TARGET_TABLE" "$BENCH_ROWS" "$BENCH_SUM"
    ;;
  verify|verify-full)
    "$HOP_JAVA_HOME/bin/java" "${java_args[@]}" "--$1" "$stage_table" "$BENCH_TARGET_TABLE" "$BENCH_ROWS" "$BENCH_SUM"
    ;;
  *) echo 'usage: run-hop.sh run|verify|verify-full' >&2; exit 2 ;;
esac
