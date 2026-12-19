# Hop Flattener

Hop's Flattener takes consecutive input rows in fixed-size blocks. The number of output fields determines the block size. It removes the selected source field, appends its values as the configured output fields in row order, and copies all other fields from the **last row** of each block. An incomplete final block is emitted with nulls in the unfilled fields; empty input produces no rows.

This operation does not group by account, entity or other keys. Sort and arrange input carefully so that a block never spans unrelated records. Hoppin requires at least one target and rejects duplicate target names or names that collide with another input field.

```toml
[[steps]]
name = "flatten two rows"
type = "flatten"
column = "amount"
into = ["amount_1", "amount_2"]
```
