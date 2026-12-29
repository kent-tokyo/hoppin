# Incremental checkpoint

What an incremental `db-input` reads next, and which row it remembers
(`crates/hoppin-engine/src/checkpoint.rs`).

```sh
formal/checkpoint/run.sh            # proofs, comparison with Rust, database run
python3 formal/checkpoint/mutations.py   # injected bugs must be caught
```

## Properties

| ID | Property | How it is checked |
| --- | --- | --- |
| CP01 | The saved column value never goes back | proof (`never_back`) |
| CP02, CP03 | Rows with the same value are told apart by the key, compared in order | proof (`condition_exact`) |
| CP04 | The remembered row is one that was read and none comes after it | proof (`pick_top`) |
| CP05 | The order rows arrive in does not matter | proof (`pick_any_order`) |
| CP06 | Reading nothing keeps the mark | proof (`empty_keeps`) |
| CP07 | `lookback` reads the window again | unit tests; SQLite date-times also below |
| CP08 | NULL never becomes the mark; rows with a NULL column are read only with `nulls-every-run` | proofs (`nulls_ignored`, `nulls_every_run`) |
| CP09 | Saving and loading changes nothing | unit test `save_and_load`; the database run loads in several runs |
| CP10 | The SQL condition keeps the rows Rust orders later | proof for the condition's shape, the same strings compared with Rust, and `crates/hoppin-cli/tests/checkpoint_matrix.rs` on SQLite |

`Check.lean` compares more than 10,000 generated cases: the condition text
Rust writes and the mark Rust saves against the model's.

## What this does not cover

- The model's values are integers. How each database orders its own text,
  numbers and times is only run for SQLite (the matrix) and in the database
  tests of CI.
- A key that does not tell rows apart: a row added later with the same value
  and the same key is not read.
- A row added later that sorts before the mark (late data). `lookback` is for
  that.
- One SQLite column that mixes numbers and text.
