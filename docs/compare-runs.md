# Compare saved execution reports

[日本語](compare-runs.ja.md)

Use `hoppin compare-runs` to compare two saved `hoppin run --json` reports. The command reads existing records and performs no pipeline or workflow actions.

Capture each report and its process exit code. This shell example uses `jq`:

```sh
status=0
hoppin run --json workflow.toml > report.json || status=$?
jq --argjson status "$status" '{exit_code: $status, report: .}' report.json > run-before.json
# Capture run-after.json in the same way for the second run.
hoppin compare-runs --json run-before.json run-after.json
```

Workflow comparisons cover action order, names, types, nesting, status, execution counts, and available child pipeline row counts. Pipeline comparisons cover overall counts, step order, and available counts by step and route. The command reports field locations such as `actions[0].name` and leaves out the compared values. Parallel workflows can produce action-order differences.

| Exit code | Result |
| --- | --- |
| 0 | Compared fields agree and required records are present. |
| 1 | Invalid input or a read error. |
| 2 | The records disagree. Differences take precedence over missing fields. |
| 3 | The comparison is incomplete. A report without its outer `exit_code` field falls into this category when no differences are found. |

The JSON report lists unavailable fields separately. Apache Hop logs require an explicit mapping to the same report fields. Leave unavailable counts unset. Use [CSV comparison](compare-csv.md) to compare output values, column order, or NULLs.
