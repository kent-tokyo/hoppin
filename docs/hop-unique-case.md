# Hop Unique Rows: case-insensitive keys

Hop's Unique Rows can compare selected fields without regard to case. Hoppin preserves this option for the consecutive-row transform, for example to count adjacent `US` and `us` entity codes as one group while keeping the first detail row. As in Hop, a later occurrence after another key starts a new group; sort first when needed.

The `unique-consecutive` step accepts an `ignore-case` list of comparison fields:

```toml
[[steps]]
name = "deduplicate entity codes"
type = "unique-consecutive"
columns = ["entity", "account"]
ignore-case = ["entity"]
count = "occurrences"
```

Case-insensitive text comparison currently accepts ASCII only. A non-ASCII value in an `ignore-case` field causes an execution error, rather than using a different Unicode comparison from Hop. Other fields may contain any supported text. Nulls and non-text values are compared normally. The importer emits a note about this limit; Unique Rows (HashSet) still reports case-sensitive comparison when its setting requests otherwise.
