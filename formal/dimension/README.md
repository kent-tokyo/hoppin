# Dimension history

The periods of the versions of one natural key in a `dimension` step
(`crates/hoppin-engine/src/dimension.rs`).

`run_chain` and `no_overlap` prove that whatever dates the changes carry, each
version ends where the next begins and no two cover the same moment.
`Check.lean` compares 12,000 histories with Rust.

Not covered: a table that already holds overlapping versions, `update` and
`update-all` columns, writing to the database, and date columns whose text is
no date.

```sh
formal/dimension/run.sh
python3 formal/dimension/mutations.py   # injected bugs must be caught
```
