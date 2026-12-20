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
PostgreSQL or SQLite database outputs. Incremental inputs, other output modes
and external side effects are rejected. Replay supports rows rejected by a cast
or validate step. It requires a typed rejected row, a primary key, a single
output and a single supported downstream path; input parse failures without a
typed row cannot be replayed. A key that already exists
is rejected rather than overwritten. The saved files are integrity checked;
corruption or a changed pipeline prevents replay. Keep the original database,
run directory and pipeline together for the lifetime of the run. Filesystem and
database durability also depend on their own storage and configuration.
