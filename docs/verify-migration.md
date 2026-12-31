# Verify a migration

[日本語](verify-migration.ja.md)

`hoppin verify-migration` compares the saved run reports and the outputs of a migration (CSV files and database tables) and gives one verdict. It runs no pipeline or workflow. Equal row counts alone do not pass: at least one output must be listed.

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

Database tables are compared by key:

```toml
[[db]]
key = ["id"]                       # required: rows come in no fixed order
before = { url = "${HOP_DB_URL}", table = "dwh.sales" }
after = { url = "${HOPPIN_DB_URL}", query = "SELECT id, amount, city FROM dwh.sales" }
options = ["--numeric", "amount"]  # any compare-csv option
```

`url` works as in [`db-input`](pipelines.md#databases); take passwords from the environment. Give `table` or a `SELECT` `query`. Columns must have the same names, so use `query` to choose or rename them. NULL and an empty string count as different. The rows are written to a temporary folder for the comparison and removed afterwards.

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

## A report to keep

`hoppin verify-migration --report reconciliation.md checks.toml` also writes the result as a Markdown document: the verdict, when it was made and by which version, one line for each check with the rows before and after and the number of differences, the SHA-256 of every compared CSV file and workbook, and a line to sign. It holds no value of a row and no database URL; table names, queries, file names and error messages are in it, so read it before you pass it on.

## In the web UI

`hoppin serve` runs the same checks on the **Compare outputs** page: give the path of the checks file relative to the folder `serve` was started in. The verdict of each check is shown, with its report under **Details**.

## Excel outputs

```toml
[[excel]]
before = "before/report.xlsx"
after = "after/report.xlsx"
sheets = ["Summary"]   # optional; all sheets by default
```

Cells are matched by sheet, row and column, and compared by stored value and type
(a whole number equals the same number with decimals). Formulas are compared by
their saved result; styles and number formats are not compared. The report lists
the first 20 differences as sheet, row, column and kind (`value`, `type`,
`missing`), never the values. A sheet on one side only is a difference.
