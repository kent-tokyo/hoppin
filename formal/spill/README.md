# Grouping on disk

`group-by` writes runs to disk when it does not fit in `memory`, merges them
and combines the parts of each group.

`spilled_equals_memory` proves that reading a group off the merged runs gives
the result of all its rows in the order they arrived, for count, sum, min,
max, first, last and concat. `Check.lean` compares 10,000 spilled groupings
with the model, and `groups_on_disk_equal_groups_in_memory` compares more
value types with grouping in memory.

Not covered: sums of binary floats and standard deviations can differ in the
last digits with the order of addition; one column mixing floats and decimals
that differ only past a float's precision.

```sh
formal/spill/run.sh
python3 formal/spill/mutations.py   # injected bugs must be caught
```
