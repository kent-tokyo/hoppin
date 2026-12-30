# Quint models replayed on the program

[Quint](https://quint.sh/) describes the same kind of model as
[TLA+](../tla/README.md), and [Quint Connect](https://github.com/informalsystems/quint-connect)
replays traces of the model on a program. This directory tries that on one
design: `hoppin run --recoverable` and `--resume`
(`crates/hoppin-engine/src/recovery.rs`).

```sh
formal/quint/run.sh                  # model checks, then the replay
formal/quint/run.sh models           # only the model checks
formal/quint/run.sh replay           # only the replay
QUINT_SEED=7 formal/quint/run.sh replay   # other traces
python3 formal/quint/mutations.py    # injected bugs must be caught
```

It needs Node.js 18, Java 17 and Rust. Quint 0.35.1 comes from npm
(`tool/package-lock.json`), the model checker TLC from Apalache 0.62.4
(checked by SHA-256).

## The model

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

`cases.txt` also lists five broken designs and the property each must violate.

## The replay

`replay/tests/recovery.rs` runs 60 random traces of up to 30 steps on real
`hoppin` processes and a SQLite file. Built with `--features fault-injection`,
`hoppin` stops at the points the model names. Each step of a trace lets one
process go on to its next point, or kills it, also between the rows and the
COMMIT. After every step these are compared with the model: the saved files,
the rows and markers in the database, where each process is and how it ended.

The test fails when no trace had one of the situations it is there for, such
as two processes writing the same output. `mutations.py` puts six bugs into
the Rust code; the replay must see each of them.

`replay/` is a Cargo workspace of its own, so its dependencies are not in the
`Cargo.lock` of the released crates.

## Limits

- Only the replayed traces are checked on the program, not every state of the
  model.
- The replay uses SQLite. Kills on PostgreSQL and MySQL are in the database
  tests.
- A kill ends the process, not the machine: lost disk writes are not covered.
- A process stops only at the named points and between the rows and COMMIT.
  What happens inside those steps at the same time in two processes is not
  replayed.
