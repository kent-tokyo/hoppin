# TLA+ models

Model checks of the parts of Hoppin where the order of steps matters: what
happens when a process stops half way, runs twice at once or is cancelled.
The Lean proofs next to this directory cover calculations; these cover
timing.

Run `formal/tla/run.sh` with Java 11 or later. It downloads TLC 1.7.4
(checked by SHA-256; set `TLA2TOOLS_JAR` to use a copy you have). Pass spec
names to check only those: `formal/tla/run.sh Scheduler Graph`.

| Spec | Code | Checked |
| --- | --- | --- |
| `AtomicIncremental` | `incremental.rs` | No row lost or written twice with stops and two runs of one job; with a lookback, no row of the window lost |
| `Checkpoint` | `checkpoint.rs`, `runner.rs`, `graph.rs` | The saved mark never passes a row an output does not have; every row arrives once stops end |
| `Recovery` | `recovery.rs` | Each output is written exactly once, also when resumed twice at once |
| `Scheduler` | `schedule/tick.rs` | One scheduled turn never starts twice, and none is passed over without a record |
| `Graph` | `graph.rs` | A join fed twice from one input does not deadlock; nothing is written unless every step succeeded |
| `Approval` | `approval.rs` | A change is approved only once it is written; a stop leaves it open again; it is not written over another change |
| `Promote` | `promote.rs` | A bundle that cannot be written whole changes nothing (a stop in the middle is not covered) |
| `SnowflakeReplace` | `snowflake_staged_replace.rs` | The replaced scope is wholly old or wholly new; a lost COMMIT is not called aborted |

`cases.txt` lists, besides the design as built, broken designs (`BUG=...`)
and the property each must violate. A broken design that passes means the
model no longer looks at what it claims to.

## From a broken design to a test

`tests.txt` names, for every case that must violate something, the Rust test
that puts the code in the same situation. `run.sh` fails when a case has no
test or the named test is gone. `crates/hoppin-cli/tests/formal_links.rs`
also checks that what `hoppin run --check` warns about does happen when the
definition is run.

## Limits

- A model is not the Rust code. A change to the order of steps in the code
  has to be made in the model too.
- The checks cover small bounds (a few rows, two processes, a few failures),
  not every size.
- Assumed: a database transaction is atomic and a primary key rejects a
  second insert; a renamed state file is whole; Snowflake transactions behave
  the same.

## What the models say about using Hoppin

- An ordinary incremental run with an appending output can write rows twice
  when it stops after the output and before the state file is saved. Use an
  upsert output, or `--atomic-incremental`.
- When `hoppin serve` stops between taking a scheduled turn and finishing
  the run, the turn is not repeated; the history shows it as stopped.
- An incremental run without `lookback` needs rows to arrive in the order of
  the incremental column and key.
