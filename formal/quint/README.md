# Quint models replayed on the program

[Quint](https://quint.sh/) describes the same kind of model as
[TLA+](../tla/README.md), and [Quint Connect](https://github.com/informalsystems/quint-connect)
replays traces of the model on a program. Two designs are checked that way:

| Model | Command | Code |
| --- | --- | --- |
| `recovery.qnt` | `hoppin run --recoverable` and `--resume` | `crates/hoppin-engine/src/recovery.rs` |
| `atomic.qnt` | `hoppin run --atomic-incremental`, with and without `lookback` | `crates/hoppin-engine/src/incremental.rs` |

```sh
formal/quint/run.sh                  # model checks, then the replay
formal/quint/run.sh models           # only the model checks
formal/quint/run.sh replay           # only the replay
formal/quint/run.sh replay atomic    # only the replay of one model
QUINT_SEED=123456789 formal/quint/run.sh replay   # other traces
python3 formal/quint/mutations.py    # injected bugs must be caught
```

It needs Node.js 18, Java 17 and Rust. Quint 0.35.1 comes from npm
(`tool/package-lock.json`), the model checker TLC from Apalache 0.62.4
(checked by SHA-256).

## The models

`recovery.qnt`: one first run and two resumes, two outputs, up to three kills.
A process saves the rows, saves `ready.json`, and then for each output looks
for its marker and writes rows and marker in one transaction. TLC visits every
state.

| Property | Meaning |
| --- | --- |
| `at_most_once` | No output is written twice |
| `marker_means_written` | A marker means the rows are there |
| `success_is_complete` | A run or resume that reports success left nothing out |
| `nothing_before_ready` | Nothing is written before `ready.json` is there |
| `eventually_all` | Once `ready.json` is there and the kills stop, every output is written |

`atomic.qnt`: two processes with the same job name, four source rows that
arrive while they run, pages of two rows, one or two kills. A process reads the
ledger once, reads a page, and commits the rows and the ledger record in one
transaction. With a lookback it first saves the window it will read, and rows
may arrive late.

| Property | Meaning |
| --- | --- |
| `no_duplicate` | No row is written twice |
| `no_loss` | The saved position never passes a row that is not in the output |
| `window_no_loss` | A closed window left out no row that was in it when it was fixed |
| `success_is_complete` | A run that reports success wrote every row that was there at its start (without a lookback) |
| `eventually_all` | Once the kills stop, every row reaches the output (three rows, without a lookback) |

`cases.txt` also lists ten broken designs and the property each must violate.

## The replay

The tests in `replay/tests/` run 60 random traces of up to 30 steps on real
`hoppin` processes and a SQLite file: one set for `recovery.qnt` and two for
`atomic.qnt`. Built with `--features fault-injection`,
`hoppin` stops at the points the model names. Each step of a trace lets one
process go on to its next point, or kills it, also between the rows and the
COMMIT. After every step these are compared with the model: the saved files,
the rows and markers or ledger records in the database, where each process is
and how it ended.

The test fails when no trace had one of the situations it is there for, such
as two processes writing the same output. `mutations.py` puts twelve bugs into
the Rust code; the replay must see each of them.

Seeds that are close to each other give mostly the same traces, so take one far
away from 1. The weekly run in CI does.

`replay/` is a Cargo workspace of its own, so its dependencies are not in the
`Cargo.lock` of the released crates.

## Limits

- Only the replayed traces are checked on the program, not every state of the
  model.
- The replay uses SQLite. Kills on PostgreSQL and MySQL are in the database
  tests.
- Without a lookback, rows arrive in the order of the incremental column, as the
  documentation requires. Changed source rows and `--reconcile` are left out.
- A kill ends the process, not the machine: lost disk writes are not covered.
- A process stops only at the named points and between the rows and COMMIT.
  What happens inside those steps at the same time in two processes is not
  replayed.
