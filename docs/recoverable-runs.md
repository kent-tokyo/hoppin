# Recoverable database runs

A recoverable run materializes its output before writing it to the database. Keep
its directory until the run and all rejected rows have been handled. It contains
input-derived data, including rejected values. On Unix Hoppin creates it with
mode 0700. Protect it with appropriate filesystem access controls and backups.

```sh
hoppin run --recoverable ./run-001 pipeline.toml
hoppin run --resume ./run-001 --connection 'output=sqlite:///path/data.db?mode=rwc'
hoppin rejects show --run ./run-001 --id 1
hoppin rejects replay --run ./run-001 --id 1 --pipeline pipeline.toml --set 'amount=42'
hoppin rejects replay --run ./run-001 --id 1 --pipeline pipeline.toml --set 'amount=42' --execute
```

Replace `output` with the output step name. Supply `--connection` for each
output. Resume uses captured output and does not reread the input. The connection
URL must match the original, including credentials. The replay command validates
by default; `--execute` writes the corrected row. Supply the original pipeline
and its parameters again. A committed row and its recovery marker share one
database transaction, so retrying after an uncertain commit does not insert the
row again. Each output commits separately; until resume finishes, some outputs
may already be visible while others are not. Do not remove or modify the
`hoppin_recovery_commits` table while a run may be resumed.

The supported initial scope is local CSV and Excel inputs and append-only
PostgreSQL, SQLite or MySQL database outputs. Incremental inputs, other output modes
and external side effects are rejected. Replay supports rows rejected by a cast
or validate step. It requires a typed rejected row, a primary key, a single
output and a single supported downstream path; input parse failures without a
typed row cannot be replayed. A key that already exists
is rejected rather than overwritten. The saved files are integrity checked;
corruption or a changed pipeline prevents replay. Keep the original database,
run directory and pipeline together for the lifetime of the run. Filesystem and
database durability also depend on their own storage and configuration.

What is checked about lost and duplicated rows: [data integrity](data-integrity.md).

## List and replay rejected rows from a recoverable run

List rejected rows as JSON Lines with `hoppin rejects list --run DIR`.
Use `--step`, `--column`, or `--reason` to filter. To filter by
`--status resolved` or `--status unresolved`, also provide the original
output connection as `--connection STEP=URL`.

For multiple corrections, provide a JSON array such as
`[{"id":1,"set":{"amount":"42"}},{"id":2,"set":{"amount":"99"}}]` to
`hoppin rejects replay-batch --run DIR --pipeline FILE --corrections FILE`.
The default validates each row. Add `--execute` to commit corrections.
Rows are committed separately. Failures are reported per ID, processing
continues, and the command exits with status 2 if any row fails. Repeating
a committed correction uses the original per-row recovery marker.

## Replay rejected rows in the Web UI

Start with a run created with `hoppin run --recoverable`. Open **Recovery**,
enter the run directory and original pipeline path on the server, and supply
the original parameters as a JSON object with string values. The pipeline can
also use the server's environment variables.

1. Open the run and filter by failed step, column, reason, or recovery status.
2. Edit values in the table or import the corrections JSON shown above.
3. Select **Validate**. Hoppin checks every proposed edit without writing to
   the destination and shows up to 100 transformed output rows.
4. Review validation errors and the preview, then select **Replay validated
   rows**. Only corrections that passed validation are written. The server
   reports progress and success or failure per row.

An active replay continues on the server after you leave the page. If the
server restarts while the recovery page stays open, reopen the run and validate
the retained edits again. Keep the corrections JSON if you need to reload the
browser. Committed corrections are recognized by their recovery markers.

The local Web UI has no user authentication. Keep the default loopback
listener for recovery work. The server holds up to eight sessions in memory
and expires idle sessions after at least 30 minutes. It loads each open run's
reject journal into memory. See the [Japanese instructions](recoverable-runs.ja.md)
for the Web UI labels.

## Atomic database incremental runs

Use a stable job name within the destination database. Start and resume with
the same command. The database stores the cursor, so the command can resume
from another machine with the same pipeline and connection settings.

```sh
hoppin run --atomic-incremental orders --batch-size 10000 orders.toml
```

Use a PostgreSQL, SQLite or MySQL table as a `db-input` with `incremental` set.
The source primary key breaks ties in the incremental column. If you set
`incremental-key`, include the full source primary key. Cursor columns must
be non-null. SQLite cursor values must be stored as integers or text.
Without `lookback`, the source must expose new rows in increasing cursor order;
late inserts and changes behind the cursor require a separate reconciliation.
Use distinct source and destination tables. Query input and re-reading null
cursor rows are outside this mode.

To reread a bounded interval, add `lookback = "2h"` to the input and use a
`db-output` with `mode = "upsert"`. Atomic lookback requires output keys that
match the complete source primary key and remain unchanged through every
transform. It updates non-key columns only when their stored values change,
including NULL and textual case differences. Its incremental column must
be a timestamp without a time zone: PostgreSQL `timestamp without time zone`,
MySQL `datetime`, or a SQLite TEXT column containing consistently formatted
`YYYY-MM-DD HH:MM:SS[.fraction]` values (one to nine fractional digits).
SQLite validates all timestamp values before each run; this scan can be costly
on large tables. Integer keys are supported. Text keys require a full unique
index with byte-distinct equality: SQLite `BINARY`, a deterministic
PostgreSQL index collation, or a MySQL `utf8mb4` binary, `NO PAD` collation.
Text key columns must be TEXT/VARCHAR on SQLite, text/varchar on PostgreSQL,
and VARCHAR on MySQL. Incompatible collations and prefix indexes are rejected.
If a loaded timestamp would lose fractional precision in a
PostgreSQL or MySQL output, or a value exceeds a declared text length, the page
is rejected before it commits. Loaded timezone-dependent output timestamp
columns are rejected. When the matching unique index is not the primary key,
specify `keys` explicitly. Partial, expression and prefix indexes do not establish a usable
key. MySQL `timestamp` is not supported in atomic lookback mode. Existing
atomic upsert jobs can add lookback while retaining their destination cursor when no other pipeline
setting changes.

Each lookback run persists its previous watermark and an upper cursor before
reading a page. Page positions and output commit together. A restart completes
the same window, then a subsequent run starts a new one. Rows arriving behind
the page position are picked up on a later run only if they are still inside
that run's lookback interval. Changes older than the interval, or concurrent
changes to the source while it is being read, require reconciliation; physical
deletes are not propagated. Keep the source cursor and key values non-NULL and
ensure the source and destination preserve the same key values. Do not run
independent jobs that modify the same destination rows concurrently; the
ledger coordinates competing runs of the same named job, not different jobs.

The path can contain select, remove, rename, cast, validate, map, if-null
and pass steps, then one PostgreSQL, SQLite or MySQL database output. A rejected
row stops its batch before it commits. Fix the source or resolve the error
before retrying. Earlier batches and their positions remain committed.
Use a fresh job and target for an initial load. An existing ordinary
incremental sidecar is not adopted as an atomic checkpoint.

Each batch writes its new cursor to `hoppin_recovery_commits` in the same
transaction as the output. If two processes read the same starting position,
only one can commit that batch number. Rerun the same command on a conflict.
Changing the resolved pipeline settings for a committed job is rejected.
Keep the recovery ledger with the destination data when backing up or
restoring the database.

MySQL destination tables and the recovery ledger must use InnoDB. Hoppin
checks the ledger schema and table engines before writing. Existing incompatible
ledgers are rejected. MySQL cursor columns must use text, date, timestamp or
signed 64-bit integer values. Decimal and floating-point cursor columns are
rejected. MariaDB is not included in this recovery mode. Database triggers and
external effects must themselves be transactional to participate in recovery.

The atomic lookback implementation is a separate mode from the ordinary
sidecar checkpoint. It does not automatically detect corrections older than
the window or capture a historical sequence of intermediate changes.

### Reconcile older corrections

After a named atomic lookback upsert job has completed, reconcile a fixed
source view without advancing its normal watermark:

```sh
hoppin run --atomic-incremental orders --reconcile \
  --missing-keys missing-orders.csv orders.toml
hoppin run --atomic-incremental orders --reconcile \
  --reconcile-from '2026-12-01 00:00:00' \
  --reconcile-until '2026-12-02 00:00:00' \
  --missing-keys missing-orders-dec01.csv orders.toml
```

Bounds are optional canonical timestamps without a time zone, in a half-open
interval `[from, until)`. The same pipeline, source primary keys, safe target
unique index and output restrictions as atomic lookback apply. The output must
also retain the incremental timestamp unchanged. Reconciliation reads the
source in one statement, captures transformed rows on private temporary disk,
and checks and loads the selected rows in a single destination transaction.
This may require disk space proportional to the input and a large database
transaction. Ensure the source database provides a consistent statement view.

Typed numeric values are checked against the destination integer or decimal
column before commit. A timestamp cannot be written to a date column unless
its time is midnight. Decimal values must survive any binary-float conversion
without changing their decimal round-trip; a 32-bit float must also preserve the
value when narrowed. Values that would be rounded are rejected rather than
silently stored differently. Atomic upserts also reject implicit conversions
between numeric and date/time value families; use an explicit cast when such a
conversion is intended. PostgreSQL and MySQL fixed-length `CHAR(n)` output
accepts only text with exactly `n` characters and no trailing ASCII space, to
avoid padding or trimming changing the stored value. These checks also apply
to atomic lookback upserts.

Only differing rows are updated. Rows present only in the destination are not
deleted: all their keys in the selected output timestamp range are written to
the required new UTF-8 CSV report. To avoid reporting a key as missing merely
because its source timestamp moved outside the selected range, membership is
checked against the full source snapshot. The report can contain sensitive
keys. An existing report file is never overwritten. Output rows and the same
unchanged watermark are committed together; competing runs of the same named
job conflict and one must be retried. Independent jobs and external writers
are not fenced and must not modify the same target concurrently.

If the process stops before commit, its output transaction rolls back. If it
stops after commit but before the report is published, rerun with a new or
still-unused report path; unchanged rows are not updated again. If report
publication fails after commit, the command says so explicitly. Abrupt
termination may leave private `hoppin-reconcile-*` directories in the system
temporary directory or a temporary report in the report's parent directory.
After confirming the process is no longer running, remove those files safely.
This operation compares current state; it does not reconstruct historical
changes or propagate source deletes.
