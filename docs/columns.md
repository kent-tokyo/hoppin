# Columns: matching, renaming and adding

## Matching file columns (`--columns`, `--match-columns`)

`--columns` lists the target columns, in the target's names. Each is read
from a file column:

| `--columns` entry | Read from |
|---|---|
| `売上番号` | the file column named `売上番号` (default: by header name) |
| `sales_no=売上番号` | the file column `売上番号`, loaded into `sales_no` |
| `sales_no=#2` | the file's 2nd column, whatever its name |

By default columns are matched by header name, so files whose columns are
in a different order (or have extra columns) load the same way.
`--match-columns position` matches by order instead: the N-th entry of
`--columns` is read from the file's N-th column (entries written
`TARGET=FILE_COLUMN` still match by name). The header row is still read
and skipped.

```sh
# 売上番号 → sales_no, 金額 → amount, any column order in the files
hoppin replace ... --columns 'YM=年月,sales_no=売上番号,amount=金額' --month-column YM --sum-columns amount ...
# By position: 1st column → YM, 2nd → sales_no, 3rd → amount
hoppin replace ... --columns YM,sales_no,amount --match-columns position ...
```

Hoppin quotes every table and column name in its SQL, so Japanese, Chinese
or Korean names need no quoting of your own. Quoted names are
case-sensitive on Snowflake and PostgreSQL: a Snowflake table created
without quotes has upper-case columns (`SALES_NO`), so write
`SALES_NO=売上番号`, not `sales_no=売上番号`. Before loading, `--execute`
checks every target column against the table and stops with the table's
spelling when only the case differs (`"sales_no" (did you mean SALES_NO?)`).

`--sum-columns`, `--month-column` and `--date-column` use the target's
names. A changed mapping changes the load fingerprint, so
`--skip-unchanged` reloads.

## Adding columns (`--add-column`)

`hoppin replace`, `hoppin replace-plan` and `hoppin db load` (replace and
append) can load columns that are not in the source files. Each
`--add-column NAME=VALUE` adds one column after the `--columns` read from
the files; repeat it for several.

| VALUE | Value of every row | Example |
|---|---|---|
| `now` / `now(ZONE)` | time of the run | `2026-12-17 07:30:05` |
| `now-tz` / `now-tz(ZONE)` | the same with its UTC offset (for `TIMESTAMP_TZ` / `timestamptz`) | `2026-12-17 07:30:05 +08:00` |
| `today` / `today(ZONE)` | date of the run | `2026-12-17` |
| `file` | source file name | `売上明細表_202611.xlsx` |
| `path` | source file path as given | `data/売上明細表_202611.xlsx` |
| `sheet` | sheet name (NULL for CSV files) | `明細` |
| `load-id` | the run's load id (`--load-id`, also in the load history) | `hoppin-202611-…` |
| `text:VALUE` | a fixed text | `text:東京支店` |

`ZONE` takes the same names as `--tz`: IANA names (`Asia/Shanghai`),
`JST`, `UTC`, Japanese / Chinese / Korean names (`北京时间`, `日本時間`) or
an offset (`+08:00`). Without a zone, `now` and `today` use `--tz` /
`HOPPIN_TZ`, else the computer's time zone.

```sh
# Load the time of the run in China time and the source file name
hoppin replace --table DB.SALES.MONTHLY --month-column 年月 \
  --columns 年月,店舗,金額 --period this-month \
  --add-column 'LOADED_AT=now(Asia/Shanghai)' \
  --add-column SRC=file \
  --execute 売上明細表_*.xlsx
```

Rules:

- The time is taken once per run: every row of one run has the same value.
- An added column cannot also be in `--columns`, a `--sum-columns` column
  or the period column (those come from the files).
- `--skip-unchanged` compares the column definitions, not their values: a
  new run time alone does not reload, a changed definition does.
- Calculations on other columns: use a `calc` step in a
  [pipeline definition](pipelines.md#expressions).
