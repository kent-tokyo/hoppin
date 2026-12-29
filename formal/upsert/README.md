# Upsert

The statements of an upsert (`plan_merge`,
`crates/hoppin-core/src/sql/plan/merge.rs`).

`upsert_again` proves that running the same upsert twice gives the same
table, when every key in the input is filled in and appears once (a repeated
key stops the load). `empty_key_adds_again` shows the exception: an empty key
matches nothing, so each run adds the row again. `Check.lean` compares 1,500
upserts run twice on SQLite.

Not covered: other databases (the Databases workflow tests them), triggers,
and text keys under a database collation.

```sh
formal/upsert/run.sh
python3 formal/upsert/mutations.py   # injected bugs must be caught
```
