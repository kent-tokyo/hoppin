# Period replace (Quick Import replace mode)

English | [日本語](period-replace.ja.md)

Reloads only the selected months or years of monthly Excel / CSV files (such as `sales_detail_202611.xlsx`) into Snowflake or PostgreSQL / MySQL / MariaDB / SQLite. `hoppin replace-plan` is a dry run that prints the SQL, `hoppin replace … --execute` runs it on Snowflake ([snowflake.md](snowflake.md)), and `hoppin db load` runs it on the other databases ([databases.md](databases.md)).

What is checked about lost and duplicated rows: [data integrity](data-integrity.md).

## Periods (`--period`, comma-separated)

| Value | Meaning |
|---|---|
| `202611` / `2026-11` | that month |
| `2026` | that year (January to December) |
| `this-month,last-month` | this month and last month on the day of the run (for daily schedules) |
| `last-N-months` | this month and the N-1 months before it |
| `this-year` / `last-year` | this year / last year |
| `20261216` / `2026-12-16` | that day |
| `today` / `yesterday` | today / yesterday on the day of the run |
| `last-N-days` | today and the N-1 days before it (at most 366) |

Days cannot be mixed with months or years (`today,this-month` is an error): one run replaces either days or months.

Relative periods decide today and this month in the time zone of the computer running Hoppin. When a server runs in UTC, set `--tz` (or the `HOPPIN_TZ` environment variable):

| Form | Examples |
|---|---|
| IANA name (any case) | `Asia/Tokyo`, `Asia/Shanghai`, `Asia/Taipei`, `Asia/Hong_Kong`, `Asia/Seoul`, `America/New_York` |
| Abbreviation | `JST`, `KST`, `HKT`, `SGT`, `UTC` |
| Name in Japanese, Chinese or Korean | the local names for Japan, China, Taiwan, Hong Kong and Korea time |
| Offset | `+09:00`, `+08:00`, `-05:00` |

- Regions with daylight saving time (such as `America/New_York`) use the offset in effect at the time of the run.
- Ambiguous abbreviations such as `CST` (China or US Central) and `IST` stop the run so they are never mistaken; use an IANA name such as `Asia/Shanghai`.
- The older `--tz-offset` / `HOPPIN_TZ_OFFSET` accept the same values.

## Replacing by day

Daily files (such as `sales_20261216.csv`) are replaced day by day.

- The period column must be a date, `--date-column`. `--month-column` (text such as `'202611'`) cannot tell days apart, so the run stops.
- A file's day is the 8-digit `YYYYMMDD` in its name (6-digit `YYYYMM` values are ignored). A monthly name such as `sales_202612.csv` stops the run as a file whose day cannot be read, so a monthly file is never mistaken for missing days.
- The same safety rules as for months: a day with no file is left alone by default (`--on-missing skip`), unreadable names and names with several days stop the run, and the stage table is checked before one `DELETE` → `INSERT` transaction.
- Days are deleted with a half-open range (`SALE_DATE >= '2026-12-15' AND SALE_DATE < '2026-12-17'`).
- `--period-from-name pattern:sales_{YYYYMMDD}_*.csv` sets where the day is.
- `--today 20261216` sets the run date for testing.

```sh
# Every day, replace today and yesterday from daily files (today is left alone until its file exists)
hoppin replace --table SALES.PUBLIC.SALES_DETAIL --date-column SALE_DATE \
  --columns SALE_DATE,STORE,AMOUNT --sum-columns AMOUNT --period today,yesterday \
  'data/sales_*.csv'
```

## How files are picked

- A file's month is the 6-digit `YYYYMM` in its name (8-digit values such as `20261130` are ignored; replacing by day uses only the 8-digit ones).
- A name with **several different months**, such as `sales_202610_fix202611.csv`, stops the run by default (`--period-from-name strict`) and lists the files, because which month is meant depends on the business. Choose with:
  - `first` / `last`: the first / last month in the name
  - `pattern:sales_{YYYYMM}_*.csv`: the whole name is matched against the pattern and the month at `{YYYYMM}` is used (`*` matches anything). A file that does not match is treated as a file whose month cannot be read
- Only files inside the selected period are used.
- A file whose month cannot be read stops the run (so it is never mistaken for a missing month, which could delete that month's data). `--skip-unrecognized` ignores such files, but the run always stops if no input can be read.
- When `--skip-unrecognized` excluded files and `--on-missing delete` would delete months without new data, the dry run lists both under "CHECK BEFORE RUNNING" (the excluded files might be the deleted months' files). Running this combination with `--execute` also needs `--allow-delete-all`.
- A column name given twice in `--columns` or `--sum-columns` is an error.
- The same file given twice (including different spellings of one path) is read once.
- A month with no file is handled by `--on-missing`:
  - `skip` (default): that month is not loaded and its existing data stays. Other months are loaded. Skipped months are recorded in `skipped_periods` in the load history. Typical for a daily `this-month,last-month` run before this month's file exists.
  - `error`: stop without loading anything.
  - `delete`: delete that month's data (same as `--allow-missing`). Deleted months are not checked for files and are recorded in `cleared_periods`.
- With no file in the period, nothing is done. A run that would only delete (with `delete`) needs `--allow-delete-all`.
- The run stops if the period column is not in `--columns`.
- The run id (`--load-id`) is unique per run by default (e.g. `hoppin-202611-20261216T073500Z-1a2b3c4d`).
- Several files for one month (for example one per store) are loaded together as that month by default; `--same-month error` stops instead.

## What a run does

1. Creates the load history table (default `<DB.SCHEMA>.HOPPIN_LOAD_HISTORY`) if it does not exist
2. Creates a temporary table shaped like the target and fills it with the file rows by batched `INSERT` (values are converted to the target column types; a value that does not fit stops the load with its file, row and column)
3. Checks (any finding stops the run without touching the target table):
   - rows outside the period, or with a NULL period column
   - a selected month with no rows
   - a `--sum-columns` total that differs from the exact total read from the files
4. In one transaction: `DELETE` (selected months) → `INSERT` (from the temporary table) → reconcile row counts and totals → record the load history → `COMMIT`. `ROLLBACK` on any failure

Two kinds of period column: `--month-column TARGET_MONTH` (text such as `'202611'`) and `--date-column SALE_DATE` (a date; deleted with a range condition, `>= '2026-11-01' AND < '2026-12-01'`).

## Leaving out total and subtotal rows (`--skip-total-rows`, `--skip-rows`)

Excel reports often have subtotal and total rows between or after the detail rows. Loaded as they are, amounts are counted twice, or the run stops with "rows outside the period" because the period column of those rows is empty.

```sh
# Leave out total and subtotal rows (Japanese, Chinese, Korean and English labels)
hoppin replace ... --skip-total-rows 'sales_detail_*.xlsx'

# Leave out rows by a condition (repeatable)
hoppin replace ... --skip-rows SALES_NO=           # SALES_NO is empty (total rows often have no number)
hoppin replace ... --skip-rows STORE=Total         # STORE is "Total"
hoppin replace ... --skip-rows KIND='Return|Test'  # KIND is "Return" or "Test"
hoppin replace ... --skip-rows ITEM~Subtotal       # ITEM contains "Subtotal"
```

- `--skip-total-rows` leaves out a row when one of its cells is, or ends with, a total label: 合計, 小計, 総計, 計 (Japanese), 合计, 小计, 总计, 總計 (Chinese), 합계, 소계, 총계 (Korean), Total, Subtotal (so `【小計】`, `東京都 小計` and `11月合計` count too). Words such as `合計金額` (total amount) or `時計` (clock) do not.
- A condition may use a column that is not loaded. A column the file does not have stops the run with the file's columns and similar names.
- After the run, the number of rows left out and the first few (file, row, reason) are printed. Totals (`--sum-columns`) are checked on the rows that remain.
- The conditions are part of the load fingerprint (`--skip-unchanged`), so changing them reloads.
- Works with `hoppin replace` and `hoppin db load` (replace and append).

## Turning month columns into rows (`--unpivot`)

Loads a report with one column per month (`STORE, 2026/04, 2026/05, ...`, wide) as rows of `STORE, TARGET_MONTH, AMOUNT` (long).

```sh
hoppin replace --table SALES.PUBLIC.SALES --month-column TARGET_MONTH \
  --columns STORE,TARGET_MONTH,AMOUNT --period this-month \
  --unpivot 2026/04..2027/03 --unpivot-to TARGET_MONTH,AMOUNT \
  --skip-total-rows sales_trend_202611.xlsx
```

- `--unpivot` takes a list of columns (`Apr,May,Jun`) or a range in the file's column order (`2026/04..2027/03`).
- `--unpivot-to LABEL,VALUE` names the two new columns. `--columns` uses the column names after unpivoting.
- When the label column is the `--month-column` (or `--date-column`), column names such as `2026年4月`, `令和8年4月`, `2026/04`, `202604` or `2026년 4월` become `202604` (`2026-04-01` for a date column). A month without a year (`4月`) cannot be placed, so the run stops and asks for the column name to be fixed.
- Then only the columns of the months being loaded (months in the file name that `--period` selects) are used, so a cumulative report that also lists past months can replace just this month. Unused columns are printed after the run.
- Empty cells do not become rows (their number is printed); `--unpivot-keep-empty` loads them as NULL rows.
- `--skip-rows` / `--skip-total-rows` work on the rows before unpivoting (the file's columns).
- Also works with `hoppin db load --mode append` (the label column gets the column names as they are).

## Guarding against large changes (`--max-change`)

A truncated monthly file, a file from another month saved under this month's name, or a test export left in the folder passes every other check if the month in the file name is right. With `--max-change 30`, before deleting anything Hoppin compares, for each month being replaced, the rows in the table now with the rows of the new files, and stops without deleting or loading anything if the row count or a `--sum-columns` total changes by more than 30%.

```text
error: the new data differs from the rows already in the table by more than --max-change 30% (old → new):
  202611  rows  12,345 → 3,210  (-74.0%)
  202611  AMOUNT  98,765,432 → 20,000,000  (-79.7%)
This often means a truncated file, a file from another month, or a test export. Nothing was deleted or loaded.
If the new files are right, run again with --max-change 80 (or leave --max-change out to skip this comparison).
```

- The comparison runs after the stage is filled and checked, before the transaction. When it stops, the target table is unchanged and the load history records `failed`.
- Months not in the table yet (a first load) are not compared, and neither are totals that were 0.
- A successful run prints the comparison too (old → new, change in percent).
- Works with `hoppin replace` and `hoppin db load` (period replace). Not with `--mode append`, which deletes nothing.
- `30` and `30%` both work (a whole number of percent).

## Example (dry run)

```sh
hoppin replace-plan --table SALES.PUBLIC.SALES_DETAIL --month-column TARGET_MONTH \
  --columns TARGET_MONTH,SALE_DATE,AMOUNT --period this-month,last-month \
  'data/sales_detail_*.xlsx'
```

## Not yet implemented

- Bulk stage paths: Snowflake `PUT` + `COPY INTO`, PostgreSQL `COPY`, MySQL `LOAD DATA LOCAL INFILE`

Running on Snowflake (`hoppin replace --execute`), file hashes in the load history and `--skip-unchanged`: see [snowflake.md](snowflake.md).
