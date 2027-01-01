# Parquet `range` against a filter, 2027-01-01

5,000,000 rows (date, id, amount), sorted by date, written by Hoppin in five
row groups (22 MB). One month (424,657 rows) is written to CSV. Release build,
4-CPU Linux cloud VM, median of 3 runs. Both outputs are byte for byte equal.

| Pipeline | Time |
|---|---:|
| `parquet-input` then `filter` | 1.27 s |
| `parquet-input` with `range` | 0.10 s |

This is the favorable case: the file is sorted by the range column. A file in
random order has every row group read, and gains little.
