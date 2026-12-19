#!/usr/bin/env python3
"""Compare Snowflake projection pushdown with Hoppin's staged pipeline.

Creates uniquely named test tables and a unique S3 prefix. Database and AWS
credentials come from the environment. See README.md before running.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import statistics
import subprocess
import sys
import time
from urllib.parse import urlsplit
import uuid


def positive(value):
    number = int(value)
    if number < 1:
        raise argparse.ArgumentTypeError("must be a positive integer")
    return number


def s3_location(url):
    parsed = urlsplit(url)
    if (parsed.scheme != "s3" or not re.fullmatch(r"[a-z0-9][a-z0-9.-]*", parsed.netloc)
            or parsed.query or parsed.fragment):
        raise ValueError("--s3-url must be an S3 bucket and optional folder")
    components = parsed.path.strip("/").split("/") if parsed.path.strip("/") else []
    if any(not re.fullmatch(r"[A-Za-z0-9_.-]+", p) or p in (".", "..") for p in components):
        raise ValueError("unsupported S3 folder")
    return parsed.netloc, "/".join(components)


def digest(path):
    with open(path, "rb") as source:
        return hashlib.file_digest(source, "sha256").hexdigest()


def pipeline(source, target, stage=None, url=None):
    extra = f'stage = "{stage}"\nstage-url = "{url}"\n' if stage else ""
    return f'''format = 1
[[steps]]
name = "read"
type = "db-input"
url = "snowflake://"
table = "{source}"
[[steps]]
name = "select"
type = "select"
columns = ["TXT", "ID"]
[[steps]]
name = "rename"
type = "rename"
[steps.columns]
TXT = "NAME"
[[steps]]
name = "write"
type = "db-output"
url = "snowflake://"
table = "{target}"
{extra}'''


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", required=True, type=Path)
    parser.add_argument("--java", required=True, type=Path)
    parser.add_argument("--jdbc-classpath", required=True, help="directory containing ProjectionSql.class and Snowflake JDBC jar")
    parser.add_argument("--stage", required=True, help="external Snowflake stage matching --s3-url")
    parser.add_argument("--s3-url", required=True, help="dedicated S3 stage URL, optionally with a folder")
    parser.add_argument("--rows", type=positive, default=100000)
    parser.add_argument("--runs", type=positive, default=7)
    parser.add_argument("--output", type=Path, required=True, help="new JSON result file; never overwritten")
    args = parser.parse_args()
    try:
        bucket, base_key = s3_location(args.s3_url)
    except ValueError as error:
        parser.error(str(error))
    if not args.stage.startswith("@") or any(c in args.stage for c in "\"'\\\n\r;"):
        parser.error("--stage must be a named external Snowflake stage")
    for name in ("HOPPIN_SNOWFLAKE_ACCOUNT", "HOPPIN_SNOWFLAKE_USER", "HOPPIN_SNOWFLAKE_PRIVATE_KEY_PATH", "HOPPIN_SNOWFLAKE_ROLE", "HOPPIN_SNOWFLAKE_WAREHOUSE", "HOPPIN_SNOWFLAKE_DATABASE", "HOPPIN_SNOWFLAKE_SCHEMA"):
        if not os.environ.get(name):
            parser.error(f"set {name}")
    if not args.binary.is_file() or not args.java.is_file():
        parser.error("--binary and --java must name existing files")
    # Exclusive creation prevents overwriting user data.
    output = args.output.open("x", encoding="utf-8")
    run_id = uuid.uuid4().hex.upper()
    suffix = "hoppin-push-bench-" + run_id.lower()
    prefix = "/".join(p for p in (base_key, suffix) if p)
    s3_url = f"s3://{bucket}/{prefix}"
    stage = args.stage.rstrip("/") + "/" + suffix
    source, fast, staged = (f"HOPPIN_PB_{run_id}_{suffix}" for suffix in ("SRC", "FAST", "BASE"))
    command = [str(args.java), "--add-opens=java.base/java.nio=ALL-UNNAMED", "-cp", args.jdbc_classpath, "ProjectionSql"]
    env = dict(os.environ, HOPPIN_SNOWFLAKE_PUSHDOWN="1")
    report = {"rows": args.rows, "warmup": 1, "runs": args.runs,
              "comparison": "Snowflake projection pushdown vs Snowflake input + S3 staged output",
              "warehouse": os.environ["HOPPIN_SNOWFLAKE_WAREHOUSE"],
              "binary_sha256": digest(args.binary), "results": [], "complete": False}
    created = []
    creating = None
    checked_prefix = False
    paths = []
    cleanup_errors = []

    def save():
        output.seek(0)
        json.dump(report, output, indent=2, ensure_ascii=False)
        output.write("\n")
        output.truncate()
        output.flush()

    def sql(query):
        result = subprocess.run(command + [query], capture_output=True, text=True)
        if result.returncode:
            raise RuntimeError(f"Snowflake SQL failed: {result.stderr.strip()}")
        return result.stdout.strip()

    try:
        existing = subprocess.run(["aws", "s3api", "list-objects-v2", "--bucket", bucket, "--prefix", prefix + "/", "--output", "json"], capture_output=True, text=True, check=True)
        if json.loads(existing.stdout).get("Contents"):
            raise RuntimeError("the generated S3 test prefix already exists")
        checked_prefix = True
        for table, columns in ((source, "ID NUMBER(38,0), TXT VARCHAR(200), FLAG BOOLEAN"), (fast, "NAME VARCHAR(200), ID NUMBER(38,0)"), (staged, "NAME VARCHAR(200), ID NUMBER(38,0)")):
            creating = table
            sql(f"CREATE TABLE {table} ({columns})")
            created.append(table)
            creating = None
        generator = (f"INSERT INTO {source} SELECT SEQ4()::NUMBER(38,0), "
                     "IFF(MOD(SEQ4(),13)=0,NULL,'商品-' || LPAD(SEQ4()::VARCHAR,6,'0'))::VARCHAR(200), "
                     f"MOD(SEQ4(),2)=0 FROM TABLE(GENERATOR(ROWCOUNT=>{args.rows}))")
        sql(generator)
        report["generator"] = generator.replace(source, "<source>")
        # Unique files are deleted in finally; never replace existing files.
        for mode, target in (("pushdown", fast), ("staged", staged)):
            path = args.output.parent / f"{run_id}-{mode}.toml"
            with path.open("x", encoding="utf-8") as file:
                file.write(pipeline(source, target, stage if mode == "staged" else None, s3_url))
            paths.append(path)
        save()
        reference = None
        for round_no in range(args.runs + 1):
            for mode in (("pushdown", "staged") if round_no % 2 == 0 else ("staged", "pushdown")):
                target = fast if mode == "pushdown" else staged
                path = paths[0] if mode == "pushdown" else paths[1]
                sql(f"DELETE FROM {target}")
                start = time.perf_counter()
                result = subprocess.run([str(args.binary), "run", "--json", str(path)], capture_output=True, text=True, env=env)
                seconds = time.perf_counter() - start
                if result.returncode:
                    raise RuntimeError(f"{mode} failed: {result.stderr.strip()} {result.stdout.strip()}")
                summary = json.loads(result.stdout)
                if (summary.get("rows_read") != args.rows or summary.get("rows_written") != args.rows
                        or summary.get("rows_rejected") != 0):
                    raise RuntimeError(f"{mode}: incorrect pipeline counts: {summary}")
                used = "Snowflake pushdown: projection executed" in result.stderr
                if used != (mode == "pushdown"):
                    raise RuntimeError(f"{mode}: unexpected execution path: {result.stderr.strip()}")
                verification = sql(f"SELECT COUNT(*), SUM(ID), HASH_AGG(NAME, ID) FROM {target}")
                if verification.split("\t")[0] != str(args.rows):
                    raise RuntimeError(f"{mode}: incorrect destination count: {verification}")
                if reference is None:
                    reference = verification
                if verification != reference:
                    raise RuntimeError(f"{mode}: destination data differs: {verification!r} != {reference!r}")
                record = {"round": round_no, "warmup": round_no == 0, "variant": mode,
                          "seconds": seconds, "verification": verification}
                report["results"].append(record)
                save()
                print(json.dumps(record, ensure_ascii=False), flush=True)
        for mode in ("pushdown", "staged"):
            times = [r["seconds"] for r in report["results"] if not r["warmup"] and r["variant"] == mode]
            report[mode] = {"median_seconds": statistics.median(times), "min_seconds": min(times), "max_seconds": max(times)}
        report["complete"] = True
    finally:
        if creating is not None:
            cleanup_errors.append(f"creation of {creating} was not confirmed; inspect it before removing it")
        for table in reversed(created):
            try:
                sql(f"DROP TABLE IF EXISTS {table}")
            except Exception as error:
                cleanup_errors.append(f"table {table}: {error}")
        if checked_prefix:
            cleanup = subprocess.run(["aws", "s3", "rm", s3_url + "/", "--recursive"], capture_output=True, text=True)
            if cleanup.returncode:
                cleanup_errors.append(f"S3 prefix {s3_url}: {cleanup.stderr.strip()}")
        for path in paths:
            path.unlink(missing_ok=True)
        report["cleanup_errors"] = cleanup_errors
        save()
        output.close()
        if cleanup_errors:
            print("Cleanup failed: " + "; ".join(cleanup_errors), file=sys.stderr)
    if cleanup_errors:
        return 1
    print(f"Results: {args.output}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
