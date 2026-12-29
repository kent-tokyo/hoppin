# Snowflake: connection and execution

English | [日本語](snowflake.ja.md)

`hoppin replace … --execute` runs a period replace plan ([period-replace.md](period-replace.md)) on Snowflake. Without `--execute` it only prints the SQL (dry run).

What is checked about lost and duplicated rows: [data integrity](data-integrity.md).

## Connection settings (environment variables)

Credentials are never written in job definitions or the repository; they come from environment variables.

| Variable | Meaning |
|---|---|
| `HOPPIN_SNOWFLAKE_ACCOUNT` | Account identifier (e.g. `myorg-myaccount`) |
| `HOPPIN_SNOWFLAKE_USER` | User name |
| `HOPPIN_SNOWFLAKE_PRIVATE_KEY_PATH` | Private key for key-pair authentication (PKCS#8 PEM). **Recommended for scheduled runs** |
| `HOPPIN_SNOWFLAKE_PRIVATE_KEY_PASSPHRASE` | Passphrase of an encrypted private key |
| `HOPPIN_SNOWFLAKE_OAUTH_TOKEN` | OAuth access token |
| `HOPPIN_SNOWFLAKE_PASSWORD` | Password authentication (for interactive use, since MFA may be required) |
| `HOPPIN_SNOWFLAKE_ROLE` / `_WAREHOUSE` / `_DATABASE` / `_SCHEMA` | Session defaults |
| `HOPPIN_SNOWFLAKE_QUERY_TIMEOUT_SECS` | Time limit per statement (default 600 seconds) |
| `HOPPIN_SNOWFLAKE_PRIVATE_KEY` | The PEM text of the private key, instead of a file (line breaks may be written as `\n`) |
| `HOPPIN_SNOWFLAKE_TOKEN` | Programmatic access token |
| `HOPPIN_SNOWFLAKE_MFA_PASSCODE` | MFA code to send with a password (a code works once and briefly, so this is for runs by hand) |
| `HOPPIN_SNOWFLAKE_HOST` | Host name to connect to, such as a PrivateLink host |
| `HOPPIN_SNOWFLAKE_QUERY_TAG` | `QUERY_TAG` of the session (default `hoppin`), to find Hoppin's statements in the query history |

Authentication uses the first one configured, in this order: key file, key text, access token, OAuth, password. Connecting is retried twice when Snowflake cannot be reached; a refused sign-in is not retried.

### More than one connection

`url = "snowflake://PROD"` in a pipeline or workflow reads the variables `HOPPIN_SNOWFLAKE_PROD_ACCOUNT`, `HOPPIN_SNOWFLAKE_PROD_USER` and so on. A named connection takes nothing from the unnamed one. Names use letters, digits and `_`. `hoppin replace`, `hoppin snowflake-schema`, `hoppin snowflake-copy` and `hoppin snowflake-check` take `--connection PROD`; the workflow actions `snowflake-warehouse` and `snowflake-replace-staged` take `connection = "PROD"`. Elsewhere, set `HOPPIN_SNOWFLAKE_CONNECTION=PROD`.

`hoppin db export --url snowflake://PROD --table SALES.PUBLIC.ORDERS` writes a table or query as CSV, and a workflow `row-count` action counts rows over a `snowflake://` URL.

### Checking the connection

```sh
hoppin snowflake-check --table SALES.PUBLIC.ORDERS \
  --stage @SALES.PUBLIC.HOPPIN_STAGE --stage-url s3://my-bucket/hoppin
```

It prints the account, user, role, warehouse, database and schema of the session, and checks that the table and the stage can be seen and that the stage points at `--stage-url`. Nothing is changed. The exit code is 1 when there is no warehouse or a check fails. `--connection NAME` picks a named connection. A workflow `check-db` action accepts a `snowflake://` URL too.

## Required privileges

The role needs:

- `USAGE` on the warehouse
- `USAGE` on the database and schema, `CREATE TABLE` in the schema (for the stage table and the load history table)
- `SELECT`, `INSERT` and `DELETE` on the target table
- With `--stage`: `USAGE` on the external stage

## What a run does

1. Creates the load history table if it does not exist
2. Creates a temporary table shaped like the target and fills it with the file rows: by batched `INSERT`, or with `--stage` by `COPY INTO` from files in an external stage (see [Bulk loads](#bulk-loads-through-an-external-stage---stage))
3. Checks: rows outside the period, months with no rows, and whether each `--sum-columns` total equals the exact total read from the files. On any problem it stops without touching the target table
4. In one transaction: `DELETE` the selected months → `INSERT` from the temporary table → **reconcile row counts and `--sum-columns` totals** (files = stage = target) → record the load history → `COMMIT`
5. On any failure: `ROLLBACK`, and record `status = 'failed'` with the error in the load history
6. With `--notify` and related options, send the result to a webhook ([notifications.md](notifications.md))

### Values and column types

Hoppin reads the column types of the target and converts CSV text before sending it, because Snowflake would round or cut some values without an error. A number with more decimal places or digits than a `NUMBER(p,s)` column holds, or a time of day other than midnight in a `DATE` column, stops the load and names the file, row and column. `1,234.50`, `▲234` and `1.5E+3` are loaded as numbers. Dates Hoppin does not recognize are left to Snowflake.

For other number and date formats, give `--decimal`, `--date-order` or `--locale`, as for `hoppin db load` (see `hoppin inspect --help`). They are then applied strictly to CSV files. Spreadsheet cells are read as they are.

`VARIANT`, `OBJECT` and `ARRAY` columns take JSON text, and `BINARY` columns take hexadecimal text. Invalid JSON, or an array where an object is expected, stops the load before the target changes.

CSV columns are matched to `--columns` by the header names (column order does not matter). A single unreadable row stops the load. In `--sum-columns` columns, amounts written as `1,234`, `▲234`, `(234)` or `¥1,234` are loaded as numbers (Snowflake would reject them as they are), and any other text stops the load. Totals are computed as 128-bit decimals, never floating point.

Excel files are matched by column name too, and read with the same options as `hoppin inspect`: `--sheet` (name or number, default the first sheet), `--header-row` (the default `auto` skips title rows to find the header), `--header-rows`, `--data-start`, `--merged fill`, `--skip-hidden`, `--password-env` and so on. Date cells are loaded as `YYYY-MM-DD` (`YYYY-MM-DD HH:MM:SS` with a time); an error cell such as `#N/A` stops the load. A whole number whose format is only zeros, such as a code shown as `001234` by the format `000000`, is loaded with the zeros Excel shows (`.xlsx` / `.xlsm`); a numeric column reads it as the same number. CSV and Excel files can be mixed. These settings are part of the load fingerprint, so changing the sheet or the header row reloads even with `--skip-unchanged`.

## Running again after a failure

A failed run can be run again as it is.

- `replace` and `db-output` load into a temporary table and change the target only in one transaction, so a failure leaves the target as it was.
- With `--stage`, each run writes to its own new folder. S3 requests that fail for a passing reason (a server error or a broken connection) are retried by the S3 client, up to 10 times within 3 minutes, before the run stops.
- When `COPY INTO` fails, its files stay in the run's folder for a look. A later run does not read them; delete them when done.
- `snowflake-copy` uses `FORCE = FALSE` by default, so Snowflake skips files it has already loaded into the table (Snowflake keeps that record for 64 days).

## Bulk loads through an external stage (`--stage`)

For large files, give an external stage and the folder its URL points at:

```sh
hoppin replace --execute … --stage @SALES.PUBLIC.HOPPIN_STAGE --stage-url s3://my-bucket/hoppin
```

Hoppin then writes the rows (with amounts converted and totalled as above) as gzip CSV files of 500,000 rows to a new folder of this run under `--stage-url`. It loads them into the temporary table with `COPY INTO … ON_ERROR = ABORT_STATEMENT`, checks that the table holds as many rows as were written, and deletes the files. When the copy fails, the files are kept (the message says where) so you can see what Snowflake was given; delete them when done. Every value is quoted in the files, so empty strings stay empty strings, NULL stays NULL, and line breaks, quotes and CJK text arrive unchanged. The rest of the run (checks, the transaction and the load history) is the same as without `--stage`.

Before writing anything, Hoppin compares `--stage-url` with where the stage points and stops when they differ.

Set up once in Snowflake (a storage integration is the usual way to give Snowflake access to the bucket):

```sql
CREATE STAGE SALES.PUBLIC.HOPPIN_STAGE
  URL = 's3://my-bucket/hoppin/'
  STORAGE_INTEGRATION = my_s3_integration;
GRANT USAGE ON STAGE SALES.PUBLIC.HOPPIN_STAGE TO ROLE HOPPIN_LOADER;
```

The folder can also be in Azure Blob Storage or Google Cloud Storage. Write `--stage-url az://container/folder` or `gs://bucket/folder` for a stage whose URL is `azure://ACCOUNT.blob.core.windows.net/container/folder` or `gcs://bucket/folder`. Azure uploads with `AZURE_STORAGE_ACCOUNT` (the account in the stage URL) and `AZURE_STORAGE_KEY`, a SAS token or a service principal; Google Cloud uploads with `GOOGLE_APPLICATION_CREDENTIALS`. The Azure and Google Cloud paths have been tested with mocks, not against real accounts.

For S3, Hoppin uploads with the usual `AWS_ACCESS_KEY_ID`, `AWS_SECRET_ACCESS_KEY` and `AWS_REGION` (`AWS_ENDPOINT_URL` for S3-compatible storage). That key needs `s3:PutObject` and `s3:DeleteObject` on the folder. Snowflake's internal stages (`PUT`) are not supported, because the Snowflake driver Hoppin uses cannot upload files.

## Re-runs (`--skip-unchanged`)

The load history records the SHA-256 of every file read (`source_hashes`) and a fingerprint of the whole load (`fingerprint`), built from:

- the target table, the period column (kind and name), the loaded columns and the sum columns
- the months loaded and the months deleted (including months deleted without new data by `--on-missing delete`)
- each file's path and SHA-256, and the file reading settings

With `--skip-unchanged`, Hoppin reads the load history first and exits without doing anything only when the **latest successful load** into the target has the same fingerprint (reported as a success, with `unchanged: true`).

- If any file changes by even one byte, the replace runs as usual
- If the latest successful load covered other months (for example a whole-year load), the replace runs
- Failed loads are not compared (a failure is always followed by a real run)
- With the same files but different months to delete (for example `--on-missing skip` last time, `delete` this time), the replace runs

File hashes are computed before the run only with `--skip-unchanged`; otherwise they are computed while the files are read for the load, so no file is read twice. A load history table created by Hoppin 0.1.0 gets the `fingerprint` column added on the next run.

This avoids needless replaces on days when a daily `this-month,last-month` job finds no updated file.

## Example

```sh
export HOPPIN_SNOWFLAKE_ACCOUNT=myorg-myaccount
export HOPPIN_SNOWFLAKE_USER=HOPPIN_LOADER
export HOPPIN_SNOWFLAKE_PRIVATE_KEY_PATH=~/.ssh/hoppin_rsa_key.p8
export HOPPIN_SNOWFLAKE_WAREHOUSE=LOAD_WH

hoppin replace --execute --table SALES.PUBLIC.SALES_DETAIL --month-column TARGET_MONTH \
  --columns TARGET_MONTH,SALE_DATE,CUSTOMER,AMOUNT --sum-columns AMOUNT \
  --period this-month,last-month --notify-failure https://hooks.slack.com/services/… \
  'data/sales_detail_*.csv'
```

Japanese, Chinese and Korean table and column names work as they are; identifiers are always quoted.

## Running from the web UI

The **Period replace** page of `hoppin serve` shows the plan, then **Run the load** runs it on the server with its `HOPPIN_SNOWFLAKE_*` variables (give a connection name for another set). Before loading, the server compares the files and the plan with what was reviewed and stops when they differ; review again in that case. One load runs at a time, and it finishes even if the page is closed. With users and passwords, only administrators can run it, and the run is recorded in the audit log with the table. The page does not offer `--stage`; copy the command for large files.

In the pipeline editor, a Snowflake connection is `snowflake://` or `snowflake://NAME`, and **Test connection** lists the tables of its database.

## Testing against a real account

Hoppin's own tests use mocks; nothing in CI connects to Snowflake. To check a release on your account, run the opt-in tests:

```sh
export HOPPIN_TEST_SNOWFLAKE=1
export HOPPIN_SNOWFLAKE_ACCOUNT=… HOPPIN_SNOWFLAKE_USER=… HOPPIN_SNOWFLAKE_PRIVATE_KEY_PATH=…
export HOPPIN_SNOWFLAKE_WAREHOUSE=… HOPPIN_SNOWFLAKE_DATABASE=… HOPPIN_SNOWFLAKE_SCHEMA=…
cargo test -p hoppin --test snowflake_live -- --test-threads=1
```

They create a table `HOPPIN_TEST_<pid>_<time>` in that schema, replace two months from CSV files (another month is left alone; Japanese text and a character beyond U+FFFF survive), run again with the same result, check that a file the checks reject changes nothing, and drop the table and its load history rows at the end. With `HOPPIN_TEST_SNOWFLAKE_STAGE` (`@DB.SCHEMA.STAGE`), `HOPPIN_TEST_SNOWFLAKE_STAGE_URL` (`s3://…`) and AWS credentials set, the same load also runs through `--stage`. The user needs the privileges above plus `CREATE TABLE` and `DROP` in the schema.

The workflow "Snowflake (real account)" runs these tests on GitHub Actions when started by hand, with the account in repository secrets (the workflow file lists them). Without the secrets it does nothing.

## Current limits

- Inputs: CSV / TSV / TXT (also gzip-compressed, such as `.csv.gz`) and Excel (`.xlsx` / `.xlsm` / `.xlsb` / `.xls` / `.ods`)
- The stage is filled by batched `INSERT` into a temporary table. One `INSERT` holds at most 16,000 bound values (2,000 rows of 8 columns, 320 rows of 50 columns) and at most Snowflake's limit of 16,384 rows. For large files use `--stage` (external stage on Amazon S3, Azure Blob Storage or Google Cloud Storage; internal stages with `PUT` are not supported)

## SQL in pipelines and workflows

A workflow `sql` action accepts `url = "snowflake://"` and runs its SQL
using the same environment settings. A pipeline `db-query` also accepts this
URL with `execute = true`. Its `params` values are bound to `?` placeholders,
including SQL NULL, rather than interpolated into the statement. Multiple
statements are executed in order and each uses the parameters from the start.
Like other `db-query` executions, statements take effect during the pipeline
run, independently of later output commits.

Without `execute`, a Snowflake `db-query` is a lookup, like on the other
databases: one `SELECT` with a `?` for each column in `params`, run once per
input row, whose columns are added to the row. It may not be another kind of
statement, and `query-column` is not available for lookups. With `execute =
true`, `inserted`, `updated`, `deleted` and `read` name columns that receive the
row counts Snowflake reports.

A lookup sends one query per input row, which is slow and costs warehouse time
for large inputs. For those, use `db-lookup`, which reads the table once.


## Reading Snowflake in a pipeline

Use `db-input` with `url = "snowflake://"` and either `query` or `table`.
Connection settings come from the `HOPPIN_SNOWFLAKE_*` environment variables
above. Result partitions are fetched as the pipeline consumes them. Exact
numbers remain decimal values, and SQL NULL remains distinct from an empty
string. Dates, times, timestamps, binary data and JSON are returned as text.
Binary values use uppercase hexadecimal; timestamps with a time zone include
an offset. VECTOR values are not supported.

```toml
[[steps]]
name = "sales"
type = "db-input"
url = "snowflake://"
query = "SELECT MONTH, AMOUNT FROM SALES.PUBLIC.MONTHLY_SALES"

[[steps]]
name = "export"
type = "csv-output"
file = "sales.csv"
```


## Incremental Snowflake input

Add `incremental = "UPDATED_AT"` to `db-input` to save a checkpoint after
the pipeline outputs commit. `incremental-key = ["ID"]` identifies rows
sharing a value. A table input uses its declared primary key by default. Without
a key, rows arriving later with the same checkpoint value may be missed.
Checkpoints and keys support Snowflake NUMBER, VARCHAR, DATE and TIMESTAMP_NTZ.
A NULL key with a non-NULL checkpoint value stops the run. Timestamp-with-zone,
FLOAT and other checkpoint types are not yet supported. Column names must match
the Snowflake result's case exactly.

For checkpoint and key columns, DATE and TIMESTAMP_NTZ values enter the pipeline
as typed dates and timestamps. Text comparisons use UTF-8 ordering even when
the column specifies another collation. `lookback = "10m"` rereads a time
window. Use an upsert output when rereading rows into a database. Numeric
lookback currently requires values within the range of Rust's `Decimal`.

## Snowflake projection pushdown

For a pipeline that reads one Snowflake table, optionally uses `select` and
`rename`, and appends to one Snowflake table, Hoppin can perform the projection
inside Snowflake. This first path is opt-in:

```bash
export HOPPIN_SNOWFLAKE_PUSHDOWN=1
hoppin run projection.toml
```

Enable it only after verifying that session-dependent masking, row-access and
other policies cannot change the source or staging results. The usual pipeline
uses separate Snowflake sessions for input and output; pushdown uses one, so
session-dependent policies can otherwise produce different results. Coordinate
schema changes during a run; the metadata check and load are separate statements.

The optimizer checks for a single linear path, base tables, matching types and
all destination columns, and currently accepts NUMBER, VARCHAR and BOOLEAN
source columns. It preserves the temporary staging table and the final
transaction. Incremental inputs, replace or merge modes, external stages,
branches, other transforms, unsupported types, capture, cancellation and live
progress use the regular executor. When metadata cannot be read or the shape is
not eligible, it also falls back without writing anything. An eligible run logs
`Snowflake pushdown` on standard error; a failure after staging begins is
reported rather than retried automatically. Filters and joins are not pushed
down yet.

### Aggregate pushdown

An eligible pipeline may end its projection with `group-by`. To enable the
additional aggregate path, set both `HOPPIN_SNOWFLAKE_PUSHDOWN=1` and
`HOPPIN_SNOWFLAKE_AGGREGATE_PUSHDOWN=1`. Enable it only after verifying that
policies cannot filter or mask the source, intermediate results, or staging
tables; aggregation materializes and reads an additional temporary table.
Coordinate concurrent schema changes as described above.

Grouping keys are limited to NUMBER and BOOLEAN. Supported aggregates are
`count()`, `count(column)`, `count_distinct(column)` for NUMBER or BOOLEAN,
and `sum(column)` for NUMBER with precision at most 18 and matching output
scale. Sum is pushed down only when the input has at most one billion rows;
larger inputs use the regular executor. The optimizer also falls back for
other shapes and aggregates. It obtains the input and group counts from the
same materialized snapshot used for output.


## Writing a pipeline to Snowflake

Use `db-output` with `url = "snowflake://"` and an existing `table`. The
column names in the pipeline must match the target's quoted Snowflake column
names. The default appends rows. Set `truncate = true` to replace every row
in the table. The replacement uses a transaction and rolls back when another
output cannot prepare or this load fails.

By default rows are inserted in batches into a temporary Snowflake table. For
large pipelines, use an external S3 stage to load compressed files with COPY:

```toml
[[steps]]
name = "Load Snowflake"
type = "db-output"
url = "snowflake://"
table = "SALES.PUBLIC.ORDERS"
stage = "@SALES.PUBLIC.HOPPIN_STAGE/pipeline"
stage-url = "s3://my-bucket/hoppin/pipeline"
```

The S3 folder must be the external stage's URL plus the same stage folder.
The Snowflake role needs permission to describe and use the stage; AWS
credentials need permission to upload and delete objects in the folder.
Hoppin verifies the stage URL before uploading, creates an isolated temporary
prefix and deletes its files after a successful COPY. If COPY fails, the files
are retained for diagnosis and their location is reported. The target is changed
only after the temporary table is fully loaded; an aborted output leaves it
unchanged. `stage` and `stage-url` support variable substitution and must be
specified together. Currently this path supports unquoted stage names and S3,
with ASCII letters, digits, `_`, `-` and `.` in folder names.

### Replacing the rows that arrive (`replace-by`)

```toml
[[steps]]
name = "Load Snowflake"
type = "db-output"
url = "snowflake://"
table = "SALES.PUBLIC.ORDERS"
replace-by = ["ORDER_DATE"]
```

In one transaction, Hoppin first deletes the target rows that have the same values in these columns as any incoming row, then inserts the incoming rows. Days that did not arrive are left as they are. An empty (NULL) value in a `replace-by` column stops the run without changes. `replace-by` cannot be combined with `mode` or `truncate`.

Text values are converted to the column types as described under [Values and column types](#values-and-column-types).

Both output paths use the target's column metadata to parse JSON text for
VARIANT, OBJECT and ARRAY and decode BINARY text as hexadecimal. Invalid JSON
or a value of the wrong JSON container type stops the load before the target
changes. Column metadata must be visible to the Snowflake role. Snowflake's
`undefined` array element is normalized to JSON `null` by the current driver;
non-finite numbers in JSON are rejected, so neither can be losslessly round-tripped.

Key-based modes
`"upsert"`, `"update"`, `"delete"` and `"insert-new"` are supported. Set `keys = ["ID"]` for one or more matching columns, or
omit `keys` to use the table primary key. The source must not contain
duplicate keys. A matching key duplicated in the target also stops the load.
These checks do not prevent another writer from changing the same keys concurrently;
coordinate writers or enforce uniqueness outside this operation. Update stops when a key is absent from the target. Key
comparisons use SQL equality, so NULL does not match NULL. Set `update` to
choose columns to change. Period replacement is not yet supported here.

## Load existing stage files

`hoppin snowflake-copy` loads files already present in a named Snowflake stage,
user stage (`@~`) or table stage (`@%TABLE`). It prints the COPY statement
unless `--execute` is supplied. For example:

```sh
hoppin snowflake-copy --table SALES.PUBLIC.ORDERS \
  --stage @SALES.PUBLIC.MY_STAGE/incoming/ --format parquet \
  --file part-0001.parquet --execute
```

CSV, JSON, Parquet, Avro, ORC and XML use Snowflake's default format options.
Each `--file` names a file relative to the stage path. Include a trailing `/`
on the stage path when selecting files inside a folder, since Snowflake does
not insert a separator automatically. Omitting all `--file`
options loads every eligible file under the specified path. Snowflake's normal
load history determines whether previously loaded files are skipped. Files are
not removed, and the default `ON_ERROR = ABORT_STATEMENT` stops the load on
errors. COPY returns its per-file results as CSV on standard output. Specify a path using
letters, digits, hyphen, underscore, dot and slash.

### Check files and handle errors

Add `--validate --execute` to check staged files without loading them.
Snowflake returns parsing and conversion errors as CSV on standard output.
The command exits with status 1 when validation reports errors. Validation does
not evaluate target-table CHECK constraints.

For a load, `--on-error` accepts `abort` (default), `continue`, `skip-file`,
`skip-file-N` or `skip-file-N%`. `continue` loads valid rows and skips invalid
rows. `skip-file` skips an entire file when it contains an error. The numeric
and percentage forms use Snowflake's per-file error thresholds. When Snowflake
reports errors or a partial load, the command exits with status 1 even when
some rows were loaded. Inspect its per-file CSV report before retrying. COPY
reports at most one error message per file with `continue`; use validation for
more detail. The original stage files remain available for investigation.

For transactional checks, use `--min-rows N --json` with explicit `--file`
entries. Duplicate requested files are rejected before connecting. Before
committing, the command requires a query ID, an unambiguous result for each
requested file, no duplicate results, a fully loaded status, equal parsed and
loaded counts, no reported error and at least N rows per file. Result paths
are matched by the stage path and file-name suffix because Snowflake reports
storage locations; ambiguous suffixes fail. This does not prove file freshness
or an expected per-file row count. Without explicit `--file` entries, the
command cannot detect an expected file that is missing from the stage.

JSON reports `begin_failed`, `rollback_failed`, or `commit_unknown` if the
corresponding transaction statement fails. `commit_unknown` means the server
may have committed: inspect the destination and query history before retrying.
If a COPY and its rollback both fail, JSON includes both errors and the COPY
query ID when available.

To check exact per-file counts, repeat `--expected-rows FILE=N` for every
explicit `--file`, for example `--file a.csv --file b.csv --expected-rows
a.csv=120 --expected-rows b.csv=80`. Counts must be positive integers; missing,
extra, duplicate or inconsistent entries fail before connecting. The COPY runs
in one transaction, and a mismatch in either file rolls back the entire load
even if the combined count matches. JSON includes `expected_rows` per matched
result and uses `unexpected_row_count` for a mismatch. `--min-rows` can be used
as an additional lower bound. This checks COPY results, not file freshness; it
does not combine separate COPY statements or DELETE/UPDATE operations.

## Inspecting and extending a table schema

`snowflake-schema` compares a declared set of columns with a live Snowflake
base table. It prints a `CREATE TABLE` when the table is absent, or `ALTER TABLE
... ADD COLUMN` for missing columns. The default is a preview; pass `--execute`
to apply the displayed changes.

```bash
hoppin snowflake-schema --table SALES.PUBLIC.ORDERS \
  --column 'ID=NUMBER(38,0)' --column '商品名=VARCHAR(200)' \
  --column 'ORDERED_AT=TIMESTAMP_TZ(9)'
```

Instead of listing every column, `--from FILE` reads the column names and types from a CSV or Excel file (every row is looked at), and `--column` replaces the type of one of them:

```bash
hoppin snowflake-schema --table SALES.PUBLIC.ORDERS --from orders.xlsx \
  --column 'ID=NUMBER(20,0)'
```

`--offline` prints the `CREATE TABLE` without connecting to Snowflake, so a table can be designed before an account is ready. `--check` reads every value of `--from` and lists, by column and row, those that do not fit the column types (the live table's types when it exists): a `NUMBER(p,s)` with too few digits or decimals, a `VARCHAR(n)` that is too short, a date that cannot be read. Nothing is created when a value does not fit, and the exit status is 1. `--decimal`, `--date-order` and `--locale` say how the file writes numbers and dates.

```bash
hoppin snowflake-schema --table SALES.PUBLIC.ORDERS --from orders.xlsx \
  --column '金額=NUMBER(12,2)' --offline --check
```

Column names are kept as they are in the file, so loads match them. Names other than upper-case ASCII words (Japanese names, lower-case names and reserved words such as `ORDER`) need double quotes in hand-written SQL; the command lists them.

Whole numbers become `NUMBER(38,0)`, decimals `NUMBER(38,scale)`, and dates, timestamps and booleans their Snowflake types; anything else is text. This is meant for creating a table: against an existing table with other types it reports the differences and changes nothing.

Names are quoted and case-sensitive. Provide Snowflake credentials and a role
that can inspect the database and schema; execution additionally needs the
relevant CREATE TABLE or ALTER TABLE privileges. The command supports NUMBER,
VARCHAR, BINARY, FLOAT, BOOLEAN, DATE, TIME, the three timestamp types, VARIANT,
OBJECT and ARRAY. It compares type and declared precision/length exactly. A
type mismatch stops all changes and is reported for manual review. Existing
columns outside the declaration remain untouched. New columns are nullable;
constraints, defaults, type changes, dropping columns, views and temporary
tables are not managed.

Snowflake DDL statements commit individually. If several columns are added and
a later statement fails, earlier additions remain; the error reports how many
succeeded. Coordinate concurrent schema changes, and review the preview again
before executing.
