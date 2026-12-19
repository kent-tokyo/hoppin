# Hop Group By: include all rows

Hop Group By can attach aggregates to each input row instead of replacing a group with one aggregate row. Hoppin imports this setting as `group-by-all`. For example, a monthly CSV can retain each entity's account details while adding the entity total to each row for reconciliation or allocation.

Groups are **consecutive**, as in Hop: sort by the group fields first if all rows for the same entity should share a total. If a key occurs again after a different key, it starts a new group. Input order is retained, and Hop's optional line number restarts at 1 for each group. An empty input returns no rows.

```toml
[[steps]]
name = "entity totals"
type = "group-by-all"
group = ["entity"]
aggregates = { total = "sum(amount)" }
line-number = "line"
memory = "64MB"
```

The aggregate and line-number names must not duplicate input fields. Existing group-by aggregate support applies; cumulative aggregates and ignoring selected rows in all-row mode are not supported and are reported on import. Some aggregate implementations, including exact median and percentiles, retain values and can use additional memory. Input rows and aggregate states can spill to temporary files; allow sufficient temporary disk space. The `memory` setting is an approximate buffer budget, not a process memory limit.
