# Moving Snowflake updates from Apache Hop 2.17.0

English | [Japanese](hop-snowflake-migration-safety.ja.md)

## Full replacement and rejected rows

When replacing an existing Snowflake table, set the minimum row count the output step requires. Accepted rows that reach the output are counted, without the header. If an output does not meet it, the pipeline commits none of its pending outputs. For Snowflake replacement the stage row count is also checked before the target table is deleted.

```toml
[[steps]]
name = "replace table"
type = "db-output"
url = "snowflake://"
table = "FIN.REPORT.SALES"
truncate = true
min-rows = 1
```

With `fail-on-rejected = true` on a child pipeline action, both reported bad rows and rows sent to an error branch are checked; one is enough to fail the child without committing its output. Rows excluded by a business filter are counted as `excluded`. Call the update SQL from the success hop.

```toml
keep-failures = true

[[actions]]
name = "convert and check"
type = "pipeline"
file = "prepare.toml"
fail-on-rejected = true

[[actions]]
name = "apply"
type = "sql"
url = "snowflake://"
file = "apply.sql"

[[hops]]
from = "convert and check"
to = "apply"
when = "success"
```

`detect-empty → abort` stops a pipeline on empty input. With several replacement inputs, `min-rows` on each final output states each condition directly. In a strict child pipeline, move immediately-executed SQL and external child processing to later actions. Several outputs commit in sequence, so put a bulk update of one Snowflake table into one action.

## Applying several CSV files of the day together

`snowflake-replace-staged` uses a stage directory ending in this run's ID and the expected row count of each file. Do not reuse a published run ID; on S3 use one prefix per run ID and never overwrite a published key.

```toml
[parameters]
RUN_ID = '${HOPPIN_WORKFLOW_RUN_ID}'

[[actions]]
name = "apply monthly sales"
type = "snowflake-replace-staged"
file = "sales-manifest.toml"
```

Example manifest:

```toml
target = "FIN.REPORT.SALES"
stage = '@FIN.REPORT.INCOMING/monthly/${RUN_ID}'
run-id = '${RUN_ID}'
header-format = "FIN.REPORT.HEADER_CSV"
columns = ["FY", "PERIOD", "SCENARIO", "CODE", "AMOUNT"]
scope-columns = ["FY", "PERIOD", "SCENARIO"]
scopes = [["FY2025", "M12", "Actual"], ["FY2026", "M1", "Budget"]]
normalize-set = '"CODE" = TRIM("CODE")'

[[files]]
name = "actual.csv"
rows = 150

[[files]]
name = "budget.csv"
rows = 98
```

For each file the target columns are matched against the CSV header, ignoring case. Then one session starts a transaction and COPYs each CSV into a work table, checks the row and error counts of each COPY response, normalizes if asked, confirms that there are no rows outside the scopes and no empty scope, deletes and inserts into the target, and commits when the count of every scope matches. A failure in the second file, normalization or a check rolls back everything in that transaction. The COPY query IDs appear in the action result. If the COMMIT response is lost, check the actual state in Snowflake before running again.

Each COPY verifies the query ID, file, expected rows, rows read and loaded, and errors. It stops on zero rows, another file, several files, partial success or a missing ID. `target`, `stage`, `run-id`, `header-format`, `work-table`, file names and scope values can use runtime variables; they are checked after expansion and scope values are quoted as SQL strings. Column names and `normalize-set` are fixed.

`rows` accepts a positive integer or a single variable such as `rows = "${ACTUAL_ROWS}"`; if it does not resolve to a positive integer, the run stops before connecting. With `manifest-sha256` on the workflow action it stops if the manifest differs from the reviewed fingerprint. With `retain-failure = true` the parent workflow fails after this action fails even if another branch succeeds.

The header check before starting finds missing, empty and mismatching files. A run ID in the path or a modification time does not prove the files are this run's: issue unique IDs on the writing side and do not overwrite published keys. If cancelling a transaction with a work table fails or the COMMIT result is unknown, check before rerunning. The guarantee covers only the update unit of this action, not other SQL actions or external processing.

COPY into the work table uses `FORCE = TRUE` and `PURGE = FALSE`; Snowflake load history is not used to identify this run. A temporary work table is created before the transaction: DDL implicitly commits an open transaction in Snowflake, so add none inside the unit ([Snowflake Transactions](https://docs.snowflake.com/en/sql-reference/transactions)). Hoppin records the transaction ID after starting and checks that the same one is active before deleting and before COMMIT. The connection library can resend a request with the same ID on a session-expired response; the server's duplicate handling in this flow has not been tested on a real account.

`hoppin replace --month-column` / `--date-column` handle day and month periods. Use the manifest above for exact combinations such as fiscal year, month and scenario. If files need different update order, match conditions or targets, write the steps as SQL actions as in the next section.

### Avoiding DDL at run time

Add `work-table = "FIN.REPORT.SALES_WORK"` to the manifest (Snowflake `db-output` takes the same setting). For the period replace CLI pass `--existing-work-table FIN.REPORT.SALES_WORK --history-table FIN.REPORT.HOPPIN_LOAD_HISTORY`. An administrator creates these first. The work table is empty and has the same columns as the target; serialize callers that share one.

```sql
CREATE TABLE FIN.REPORT.SALES_WORK LIKE FIN.REPORT.SALES;

CREATE FILE FORMAT FIN.REPORT.HEADER_CSV TYPE = CSV
  PARSE_HEADER = FALSE SKIP_HEADER = 0
  FIELD_OPTIONALLY_ENCLOSED_BY = '"'
  ESCAPE_UNENCLOSED_FIELD = NONE
  EMPTY_FIELD_AS_NULL = FALSE NULL_IF = ()
  ERROR_ON_COLUMN_COUNT_MISMATCH = TRUE;
```

Before naming an existing history table, review the `CREATE TABLE` / `ALTER TABLE` that `hoppin replace-plan` prints. The run role needs `USAGE` on database, schema, warehouse, external stage and file format, and `SELECT`, `INSERT`, `DELETE`, `UPDATE` as required on the tables.

## Snowflake Scripting

A workflow action with `type = "sql"` and `url = "snowflake://"` sends the whole SQL file to Snowflake as one statement; semicolons, `$$`, `$1` and quotes pass through. With `variables = ["YYYYMM"]` only `${YYYYMM}` is expanded; `variables = []` turns expansion off. Expansion is text substitution, so pass a validated six-digit value here.

```toml
[parameters]
YYYYMM = "202612"

[[actions]]
name = "check script"
type = "sql"
url = "snowflake://"
variables = ["YYYYMM"]
sql = """
EXECUTE IMMEDIATE $$
BEGIN
  RETURN '${YYYYMM}';
END;
$$
"""
```

To check COPY results later, save `SQLID` right after each COPY into its own variable. This example copies into a work table, updates it, then reads the first COPY result; it rolls back on failure and re-raises to the parent. Check further COPYs the same way.

```sql
EXECUTE IMMEDIATE $$
DECLARE
  copy_actual_id VARCHAR;
  good_files INTEGER;
  copy_mismatch EXCEPTION (-20001, 'unexpected COPY result for actual.csv');
BEGIN
  BEGIN TRANSACTION;
  COPY INTO FIN.REPORT.SALES_WORK
    FROM @FIN.REPORT.INCOMING/monthly/run-20261221/
    FILES = ('actual.csv')
    FILE_FORMAT = (TYPE = CSV PARSE_HEADER = TRUE FIELD_OPTIONALLY_ENCLOSED_BY = '"')
    MATCH_BY_COLUMN_NAME = CASE_INSENSITIVE ON_ERROR = ABORT_STATEMENT;
  copy_actual_id := SQLID;

  UPDATE FIN.REPORT.SALES_WORK SET CODE = TRIM(CODE);

  SELECT COUNT(*) INTO :good_files
    FROM TABLE(RESULT_SCAN(:copy_actual_id))
    WHERE "status" = 'LOADED' AND "rows_loaded" = 150 AND "errors_seen" = 0;
  IF (good_files <> 1) THEN
    RAISE copy_mismatch;
  END IF;
  ROLLBACK;
  RETURN copy_actual_id;
EXCEPTION
  WHEN OTHER THEN
    ROLLBACK;
    RAISE;
END;
$$
```

The example rolls back even on success; it is a behavior check. In production keep start to commit in the same block. `CREATE` / `ALTER` / `DROP` are done by an administrator outside transactions. A COPY that processes no file can return a different shape than the row-count result; the query error is raised as an exception and rolled back.

- [Query IDs in Snowflake Scripting](https://docs.snowflake.com/en/developer-guide/snowflake-scripting/query-id)
- [Exceptions in Snowflake Scripting](https://docs.snowflake.com/en/developer-guide/snowflake-scripting/exceptions)
- [Snowflake transactions](https://docs.snowflake.com/en/sql-reference/transactions)
- [COPY output columns](https://docs.snowflake.com/en/sql-reference/sql/copy-into-table#output)

## COPY, Hop transforms, dates and text

- `snowflake-copy --match-by-name` uses `PARSE_HEADER = TRUE` and `MATCH_BY_COLUMN_NAME = CASE_INSENSITIVE` for CSV. With `--header-format FIN.REPORT.HEADER_CSV --required-column CODE --required-column AMOUNT` and all `--file` values, the headers are checked to match exactly before COPY. `--min-rows 1` checks the rows loaded per file and cancels on shortfall or partial failure. Add `--force` only to reload a corrected file. `no_files_processed` in `--json` includes Snowflake's skips; check arrival with a run-ID path and the header check.
- Hop `ExecSQL` / `ExecSql` with one `RowGenerator` of no fields and `limit=1` as the origin becomes a one-time execution. A recognized Snowflake connection becomes `snowflake://`; a variable connection name is resolved from the environment file or project variables given at import. Credentials come from `HOPPIN_SNOWFLAKE_*`. Settings that cannot be converted, such as a single bound script or row-count output fields, are reported with the step and reason.
- Per-row time: `format_date(zoned_time('Asia/Tokyo'), 'yyyy/MM/dd HH:mm:ss.SSS')`. A value fixed at pipeline start: `format_date(zoned_time('Asia/Shanghai', '${HOPPIN_RUN_STARTED_UTC}'), 'yyyy/MM/dd HH:mm:ss.SSS')`. The first day of a `YYYY/MM` value: `to_date(concat(month, '/01'), 'yyyy/MM/dd')`. Remove footer rows first, apply `validate` with `required = true` to detail rows, convert the date, then filter the target year. With `fail-on-rejected = true` a nonexistent or missing required date fails the child.
- CSV input with `encoding = "Windows-31J"` and `null-values = ['\N']` distinguishes empty text, the string `NULL` and NULL written as `\N`. CSV output accepts `quote-all = true` and `null-token = '\N'`; set the same NULL token in the Snowflake file format. To keep long numbers and leading zeros, store Excel cells as text from the start: digits Excel already rounded cannot be recovered.
- `select` with `keep-unspecified = true` puts the listed columns in order, followed by the others in their original order. This reflects Hop's `select_unspecified`: with 18 of 19 columns listed, `N` gives 18 columns and `Y` 19.

## Missing files, fallback and workflow counts

Check a shared folder with `file-exists`; the last name may contain `*` and `?`. With `allow-missing = true` a readable folder with no match follows `when = "missing"`; `nonempty = true` fails on an empty match.

```toml
[parameters]
RUN_ID = '${HOPPIN_WORKFLOW_RUN_ID}'

[[actions]]
name = "arrival"
type = "file-exists"
file = '\\server\finance\sales_*.csv'
allow-missing = true
nonempty = true

[[actions]]
name = "main conversion"
type = "pipeline"
file = "main.toml"
fail-on-rejected = true

[[actions]]
name = "fallback conversion"
type = "pipeline"
file = "fallback.toml"
fail-on-rejected = true

[[actions]]
name = "publish main"
type = "publish-s3"
file = 'work/${RUN_ID}/main.csv'
to = 's3://finance-intake/monthly/${RUN_ID}/actual.csv'

[[actions]]
name = "publish fallback"
type = "publish-s3"
file = 'work/${RUN_ID}/fallback.csv'
to = 's3://finance-intake/monthly/${RUN_ID}/actual.csv'

[[hops]]
from = "arrival"
to = "main conversion"
when = "success"

[[hops]]
from = "main conversion"
to = "publish main"
when = "success"

[[hops]]
from = "main conversion"
to = "fallback conversion"
when = "data-failure"

[[hops]]
from = "fallback conversion"
to = "publish fallback"
when = "success"
```

Each candidate writes its own local file with `csv-output` and `min-rows = 1`; include `RUN_ID` in all its outputs. `data-failure` is taken only on rejected rows or an unmet minimum, not on connection, permission, definition or S3 publish errors. `publish-s3` uses a conditional write that only creates the key. Large files are uploaded to `__hoppin_publish/` in the same bucket and published with S3's conditional copy. Connect the real Snowflake load only after publishing succeeds, passing the same run ID and file name to the manifest.

A workflow that must keep the original failure after notifying uses `keep-failures = true`. Put dependent work on success hops and independent work on its own start. `hoppin run workflow.toml --json` reports the run ID, action results, rows read, written, excluded and rejected by child pipelines, the failed actions and top-level restart candidates. `hoppin run workflow.toml --resume-from NAME` continues from there. Written counts are committed rows; read counts after a mid-way failure are those so far. To treat a successful fallback as overall success, keep the default `keep-failures`.

## Comparison and acceptance tests

```text
hoppin compare-csv --key invoice_no --key line_no --numeric amount --null-token '\N' --json hop.csv hoppin.csv
```

Headers must have the same names and order. Only columns named numeric are normalized for separators and trailing zeros; code columns are compared as text. With a composite key, missing rows are counted both ways; JSON output lists duplicate extra rows, NULL counts per column and differences. Values of duplicated keys are not compared.

Put two fixed rows in a test target and, after a rollback, check every column from another session.

| Test | Pass condition |
|---|---|
| Header only, all rows excluded, all rows bad | Fails; the two rows remain |
| 99 good rows and 1 bad | Child fails; success SQL does not start; table unchanged |
| Second file missing, empty or only the previous one | Fails without starting the delete |
| Type error, short count or work-table UPDATE failure | Table unchanged; a permanent work table is back to its earlier state |
| Year, month or scenario outside the scope, or zero rows in a scope | Table unchanged |
| Both files good | COPY counts and table values match; other scopes kept |
| `EXECUTE IMMEDIATE $$ BEGIN RETURN 1; END; $$` and a re-raised exception | First succeeds, second fails the parent |
| Shared folder missing, empty or unreadable | Only missing takes `missing` |
| Leading zeros, 17-digit numbers, Japanese, quotes and line breaks, NULL tokens | All columns match after re-reading the CSV and Snowflake COPY |
