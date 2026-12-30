# Compatibility and upgrades

English | [Japanese](compatibility.ja.md)

What a newer release of Hoppin keeps working, from 1.0.0 on. Before 1.0.0 the
same is the intent, but a minor release may break it and says so in the
[CHANGELOG](../CHANGELOG.md).

## Kept through all 1.x releases

- **Definition files** (`format = 1`: pipelines, workflows, pipeline tests).
  A file a 1.x release reads is read by every later 1.x release. A release
  refuses a file from a newer format with "needs a newer Hoppin". New settings
  are optional, and an older release may refuse a file that uses one.
- **The run history file** (`.hoppin/history.sqlite`). A newer release opens
  it and keeps its runs, schedules and saved connections. Going back to an
  older release after that is not tested: keep a copy first.
- **Command names, options and exit codes** of `hoppin`, and the functions of
  the Python package and of the `hoppin` Rust crate. One that is replaced keeps working until 2.0.0 and is
  listed as deprecated in the CHANGELOG.

CI checks these against records in `fixtures/compat/`: definition files of
earlier releases are still read; no command or option named by `--help` is
removed; no Python name, parameter, default value or annotated return type
changes. The routes of the HTTP API are recorded too, so that removing one is
deliberate, although the API is not promised.

## What may change

- **Results, when they were wrong.** A fix that changes output is listed in the
  CHANGELOG under "Changed" or "Fixed".
- Messages and logs meant for people, the Web UI, and the HTTP API the Web UI
  uses.
- The Rust APIs of the `hoppin-*` crates. Use the [`hoppin` crate](rust.md)
  instead.
- Anything documented as a preview.

## Upgrading

1. Read the CHANGELOG sections since your release.
2. Copy `.hoppin/` and your definitions (keeping them in Git does this for the
   definitions).
3. Run your [pipeline tests](tests.md) and `hoppin run --check` with the new
   release before the schedules use it.
4. Definitions imported from Apache Hop are not rewritten by an upgrade. See
   what a new import would change with `hoppin hop import --diff` (given the
   original Hop files); it writes nothing. See
   [Moving from Apache Hop](hop-migration.md).

## Not verified

Loads into a real Snowflake account are not part of the release tests; they use
stand-ins. Test your own loads there before relying on them.

`hoppin serve` has not yet been run continuously for 24 or 72 hours. A weekly
job runs one pipeline in it again and again for 20 minutes and fails when the
memory keeps growing. The same check runs for any time on a Linux machine:
`python3 scripts/soak.py target/release/hoppin --minutes 1440` (the samples go
to `soak.csv`).
