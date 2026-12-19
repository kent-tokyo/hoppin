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
  run-s3|run-s3-excel)
    : "${BENCH_S3_BUCKET:?}" "${BENCH_S3_STAGE:?}"
    [[ "$BENCH_S3_BUCKET" =~ ^[a-z0-9][a-z0-9.-]{1,61}[a-z0-9]$ ]] || { echo 'invalid S3 bucket' >&2; exit 2; }
    BENCH_S3_RUN_ID=$(uuidgen | tr '[:upper:]' '[:lower:]')
    [[ "$BENCH_S3_RUN_ID" =~ ^[0-9a-f-]{36}$ ]] || { echo 'invalid run ID' >&2; exit 2; }
    export BENCH_S3_RUN_ID
    prefix="s3://${BENCH_S3_BUCKET}/hop-benchmark-${BENCH_S3_RUN_ID}"
    cleanup() {
      if ! aws s3 rm "$prefix/" --recursive >/dev/null; then
        echo "warning: could not remove temporary files at $prefix/" >&2
      fi
    }
    trap cleanup EXIT
    pipeline=hop-s3-prototype.hpl
    if [[ "$1" == run-s3-excel ]]; then pipeline=hop-s3-excel.hpl; fi
    HOP_SHARED_JDBC_FOLDERS="$HOP_JDBC_DIR" "$HOP_HOME/hop-run.sh" --in-memory \
      "--project-locations=bench=$HOP_PROJECT" --project=bench --runconfig=local \
      "--file=$script_dir/$pipeline" \
      "--parameters=BENCH_INPUT=$BENCH_INPUT,BENCH_S3_OUTPUT=$prefix/out" --level=ERROR
    "$HOP_JAVA_HOME/bin/java" --add-opens=java.base/java.nio=ALL-UNNAMED \
      -cp "${BENCH_JAVA_CLASSES}:${BENCH_JDBC_JAR}" HopS3Copy "$stage_table"
    "$HOP_JAVA_HOME/bin/java" "${java_args[@]}" "$stage_table" "$BENCH_TARGET_TABLE" "$BENCH_ROWS" "$BENCH_SUM"
    ;;
  verify|verify-full)
    "$HOP_JAVA_HOME/bin/java" "${java_args[@]}" "--$1" "$stage_table" "$BENCH_TARGET_TABLE" "$BENCH_ROWS" "$BENCH_SUM"
    ;;
  *) echo 'usage: run-hop.sh run|run-s3|run-s3-excel|verify|verify-full' >&2; exit 2 ;;
esac
