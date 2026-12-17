# Pipeline definitions

English | [Japanese](pipelines.ja.md)

A pipeline definition is a TOML file that lists the steps of a pipeline. Pipelines imported from Apache Hop (`hoppin hop import`), and later pipelines built in the web UI or from Python, all use this one format and run on the same engine:

```sh
hoppin run sales.toml
hoppin run --param YM=202612 sales.toml
hoppin run --check sales.toml      # check the columns of every step; write nothing
```

```toml
format = 1
name = "売上明細の取込"

[parameters]
YM = "202611"

[[steps]]
name = "売上明細"
type = "excel-input"
file = "data/売上明細表_${YM}.xlsx"
sheet = "明細"

[[steps]]
name = "対象行"
type = "filter"
condition = "金額 >= 0 and 区分 in ('通常', '返品')"

[[steps]]
name = "列名"
type = "rename"
columns = { "伝票番号" = "SALES_NO", "金額" = "AMOUNT" }

[[steps]]
name = "出力"
type = "csv-output"
file = "out/売上_${YM}.csv"
```

Steps run in the order written. Phase 1 runs one chain: an input first, transforms, an output last. `[[hops]]` (`from` / `to`) can give another order; branches and merges come with the graph engine (roadmap Phase 2). Relative paths are relative to the definition file.

## Steps

| Type | Settings |
|---|---|
| `csv-input` | `file`; `encoding` (detected if left out), `delimiter` (detected; `\t` for tab), `header` (`true` / `false`, detected) |
| `excel-input` | `file`; `sheet` (first sheet if left out), `header-row` (1-based; `0`: no header; detected if left out) |
| `db-input` | `url`; `query` (`SELECT ...`) or `table` (`schema.table`, read whole) |
| `select` | `columns = ["a", "b"]`: keep these columns, in this order |
| `remove` | `columns = ["a"]`: drop these columns |
| `rename` | `columns = { "old" = "new" }` |
| `constant` | `columns = { "name" = "value" }`: add columns with a fixed text |
| `cast` | `columns = { "amount" = "decimal(12,2)" }`: `string`, `integer`, `decimal(p,s)`, `float`, `boolean`, `date`, `timestamp`; a value that does not fit rejects the row |
| `filter` | `condition`: keep matching rows |
| `pass` | nothing (keeps the place of a Hop Dummy transform) |
| `csv-output` | `file`; `encoding` (UTF-8), `delimiter` (`,`) |
| `excel-output` | `file` (`.xlsx`) |
| `db-output` | `url`, `table`; `truncate` (`true`: delete the table's rows first) |

Every step has a `name` (unique) and may have a `note`. Input columns are text until a `cast` step converts them.

## Databases

`db-input` and `db-output` work with PostgreSQL (`postgres://user:password@host:5432/db`), MySQL (`mysql://...`), MariaDB (`mariadb://...`) and SQLite (`sqlite://path/to/file.db`). Keep the password out of the file with a parameter whose value comes from the environment:

```toml
[parameters]
DWH_URL = "postgres://etl:${DWH_PASSWORD}@db.example.com:5432/dwh"

[[steps]]
name = "売上"
type = "db-output"
url = "${DWH_URL}"
table = "public.sales"
truncate = true
```

`db-output` adds the rows to an existing table in one transaction: all rows or none. With `truncate = true` the old rows are deleted in the same transaction, so a failed run leaves the table as it was. Text values are converted to the column types (`12,000`, `▲300`, `令和8年11月4日`); a value that does not fit stops the load before the table is changed, with its row and column. Each load is recorded in `hoppin_load_history`. Columns are matched by name, with a hint when only the case differs.

## Conditions

```text
金額 >= 0
区分 in ('通常', '返品') and 備考 is null
not (`売上 日` < '2026-11-01') or 区分 starts with '返'
```

`=`, `!=` (`<>`), `<`, `<=`, `>`, `>=`, `is null`, `is not null`, `in (...)`, `contains`, `starts with`, `ends with`, `and`, `or`, `not`, parentheses. Column names with spaces go in backticks. Numbers compare as exact decimals, and business formats in the data (`12,000`, `▲300`, `(500)`) count as numbers; other values compare as text, dates in ISO order. A comparison with an empty value (NULL) is false. A row whose value is not a number where the condition expects one is rejected and reported, not dropped.

## Parameters

`${NAME}` works in every text setting. The value comes from `--param NAME=VALUE`, then the environment variable `NAME`, then `[parameters]`. A default under `[parameters]` may itself use `${OTHER}`. A name with no value stops the run before anything is read. `--param` only accepts names listed under `[parameters]`, so a typo is caught.

## Results

`hoppin run` prints rows read, written, left out by filters and rejected, and the first rejected rows with file, row and reason. Exit status: 0, 2 when rows were rejected, 1 on an error. A CSV output is written under a temporary name and moved into place at the end.
