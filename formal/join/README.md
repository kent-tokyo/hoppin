# Joins

`join` (`crates/hoppin-engine/src/join/merge.rs`) merges two inputs sorted by
key.

`join_count` proves that inner, left, right and full joins give as many rows
as their definitions, whatever order the inputs arrive in. `Check.lean`
compares the rows and their order with Rust on 3,000 joins, some of them on
disk.

Not covered: cross joins, several key columns and value types (see
[keys](../keys/README.md) and [spill](../spill/README.md)).

```sh
formal/join/run.sh
python3 formal/join/mutations.py   # injected bugs must be caught
```
