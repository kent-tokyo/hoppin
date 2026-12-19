# Snowflake comparison runner

`compare.py` runs each configured command in a seeded initial order that rotates between
rounds. It verifies the destination after every invocation, including warmups,
and stops on the first failure. It records the input SHA-256, individual
wall-clock times and their median in JSON. Run with Python 3.

```sh
python3 benchmarks/snowflake/compare.py benchmark-config.json --output result.json
```

The configuration contains an input path and at least two variants. Each
command and verifier is an array of executable arguments, without shell
expansion. Set connection credentials in the environment, not in this file.
The input path is hashed for identification. Include the same path in each
command where needed. The runner measures process startup through process exit.
The verifier runs outside that interval.

```json
{
  "input": "/path/to/input.csv",
  "variants": [
    {"name": "hoppin", "command": ["/path/to/hoppin-run"], "verify": ["/path/to/verify-hoppin"]},
    {"name": "hop", "command": ["/path/to/hop-run"], "verify": ["/path/to/verify-hop"]}
  ]
}
```

The verifier must exit nonzero on any mismatch. It should validate row counts,
values, totals and the preservation of unaffected periods. Commands must have
matching load and transaction semantics before their timings are presented as
an equivalent comparison. Record product versions, warehouse settings and
pipeline configuration alongside results. The runner cannot itself establish
that commands have equivalent semantics or measure phase timings, network
isolation or credit usage. Optional sampled memory is described below.

## Apache Hop staging and replacement

Compile `HopReplace.java` with Java 21 and supply the directory as
`BENCH_JAVA_CLASSES`. Set `BENCH_JDBC_JAR` to Snowflake JDBC 4.4.2 and
`HOP_JAVA_HOME` to the Java installation. Configure `HOP_HOME`, `HOP_PROJECT`
and `HOP_JDBC_DIR` for Hop 2.20. The project must provide a connection called
`snowflake` and a local run configuration. Provide credentials through the
`HOPPIN_SNOWFLAKE_*` environment variables and Hop connection configuration.

Set `BENCH_INPUT`, `BENCH_SCHEMA`, `BENCH_STAGE_TABLE`, `BENCH_TARGET_TABLE`,
`BENCH_PERIOD`, `BENCH_ROWS`, `BENCH_SUM`, and `BENCH_HISTORY_TABLE`. The source must contain the
three CSV columns PERIOD, DESCRIPTION and AMOUNT for one period. The staging
and target tables must already exist and have compatible columns. Stage and
target and history tables must be distinct, including when names are qualified
differently. Only simple unquoted identifiers are supported. The staging table
is truncated on each run. Use only dedicated benchmark tables. The Hop connection
must use the same database and schema as `HOPPIN_SNOWFLAKE_DATABASE` and
`HOPPIN_SNOWFLAKE_SCHEMA`, which are used to resolve table names for safety checks. Run `bash benchmarks/snowflake/run-hop.sh run` and
use the same script with `verify` as the comparison runner's verification
command. Use `verify-full` to compare all stage and target rows, including
duplicates and NULLs, after the benchmark. The stage must still contain the
same expected input. Input and table parameter values must not contain commas.

Hop uses a Snowflake user stage. Hoppin's tested path uses an S3 external
stage. The Hop helper checks period, count and sum, computes a source hash, and
records it in a separate benchmark history table within the replacement
transaction. Its history schema and checks differ from Hoppin and it does not
compute Hoppin's load fingerprint. Treat measured differences as descriptive until those semantic
and storage differences are addressed.

For a repeatable input with distinct descriptions and signed decimal amounts,
run `python3 benchmarks/snowflake/generate.py data_202612.csv --rows 1000000`.
The generator prints the exact expected total in cents. Convert that integer to
a decimal amount when setting `BENCH_SUM`. It refuses to overwrite a file.

Pass `--sample-memory` to `compare.py` to sample the combined RSS of each
command and its descendants every 50 ms. This option requires `psutil`. The
report stores each run's maximum observed byte count. Short-lived peaks may be
missed, shared pages may be counted more than once, and sampling adds overhead.

Hop 2.20's Snowflake Bulk Loader exposes user, table, and named internal stage
locations. It uploads with PUT, which [Snowflake documents as supporting internal
stages rather than external stages](https://docs.snowflake.com/en/sql-reference/sql/put).
Consequently this transform cannot use the S3 external stage configured for
Hoppin through its normal PUT path. A same-stage comparison requires an
additional Hoppin internal-stage upload path or a different Hop pipeline that
uploads to S3. Until then, retain the stage distinction in published results.

`hoppin replace --execute --profile --profile-output profile.json` emits
client-observed connection time, preflight SQL time, plan wall time, cumulative COPY calls,
query calls, other SQL calls, and the call count. Durations are nanoseconds.
SQL timings include network and server wait, and do not include connection
setup. The plan wall time includes loading, compression, transfer, checks and
other plan steps. The report does not capture peak memory or CPU time. `source_read_calls`
accumulates row retrieval time including decoding, parsing, hashing and source
transformations. `upload_wait` records time blocked joining upload workers,
not total transfer time. `upload_worker_calls` sums the elapsed time inside
upload workers, including client setup, file reads and network transfer.
Workers can overlap. `compression_worker_calls` sums worker time spent in
gzip writes, finalization and file synchronization, excluding waiting for input.
Compressed byte and file counts are also reported.
Work may overlap, so these values cannot be added to obtain wall time. Per-row
timing has overhead and is enabled only with profiling. Profiling output is
best-effort and a write failure does not change the load outcome.

`bash benchmarks/snowflake/run-hop.sh run-s3` uses Hop's S3 VFS output,
splits gzip CSV at 500,000 rows, copies from a Snowflake external stage,
validates, and performs transactional replacement with benchmark history.
Compile `HopS3Copy.java` into `BENCH_JAVA_CLASSES` along with `HopReplace.java`.
Set `BENCH_S3_BUCKET` and `BENCH_S3_STAGE` to the matching dedicated S3 bucket
and Snowflake external stage. The AWS CLI and credentials must be available.
The script creates a unique run prefix and attempts to remove that prefix on
exit. A hard kill or a failed cleanup can leave objects behind. The staging
table is truncated before COPY and must be dedicated to this benchmark.

A one-million-row test completed the S3 output, COPY, history and replacement
path and passed `verify-full`. A deliberately invalid stage caused COPY to fail
and the run prefix was removed. The same S3 backend is now available to both
paths, but Hop's CSV NULL, escaping and failure behavior, as well as history
schema and fingerprint, still require equivalence checks. The results above
were collected with Hop's user stage and do not measure this new path.

The `edge_202612.csv` fixture covers commas, quotes, embedded newlines,
Japanese text, empty fields, and the default NULL tokens `NULL`, `null`, and
`\N`. Both paths loaded its eight rows through the shared S3 stage and the
results passed `verify-full` on the dedicated Snowflake account. This is a
fixed set of cases and does not establish general CSV or failure equivalence.

Use `run-s3-excel` in place of `run-s3` for the provided XLSX sample. The
Excel pipeline reads the `Sales` sheet with a header and all three fields as
strings. A 100,000-row string-cell workbook was checked against Hoppin with
`verify-full` on the dedicated account. Other sheets, formulas, dates and
number formatting require separate tests.

`wrong_period_202612.csv` has two rows, one outside the target period. On the
dedicated account, `run-s3` with `BENCH_ROWS=2` and `BENCH_SUM=3` failed its
stage validation before replacement. The existing target retained its prior
row count and amount sum, and the temporary S3 prefix was removed. The check
was not a complete before/after comparison of all target rows.

With `--sample-memory`, the runner also reports `sampled_cpu_seconds`, the sum
of the last observed user and system CPU times for each observed process.
Divide by wall time for an approximate average number of busy CPU cores. The
sampling misses processes that start and finish between samples and work after
a process's last sample, so it can underestimate CPU time. It excludes the
separate verification command and is not a process-accounting total.
