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
