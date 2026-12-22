# Verify a migration

[日本語](verify-migration.ja.md)

`hoppin verify-migration` compares the saved run reports and the CSV outputs of a migration and gives one verdict. It runs no pipeline or workflow. Equal row counts alone do not pass: at least one output must be listed.

```toml
# checks.toml; paths are relative to this file
[runs]
before = "run-before.json"   # see compare-runs
after = "run-after.json"

[[csv]]
before = "hop/sales.csv"
after = "hoppin/sales.csv"
options = ["--key", "id", "--numeric", "amount"]   # any compare-csv option
```

```sh
hoppin verify-migration --json checks.toml
```

| Exit code | Verdict |
| --- | --- |
| 0 | Every check passed. |
| 1 | A check could not run (invalid input or a read error). |
| 2 | Something differs. |
| 3 | A run report is incomplete and nothing differs. |

CSV values are left out of the report unless a check passes `--max-details`. See [execution report comparison](compare-runs.md) and [CSV comparison](compare-csv.md).
