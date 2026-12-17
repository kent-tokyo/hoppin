# Period replace (Quick Import replace mode)

English | [日本語](period-replace.ja.md)

Reloads only the selected months or years of monthly Excel / CSV files (such as `sales_detail_202611.xlsx`) into Snowflake or PostgreSQL / MySQL / MariaDB / SQLite. `hoppin replace-plan` is a dry run that prints the SQL, `hoppin replace … --execute` runs it on Snowflake ([snowflake.md](snowflake.md)), and `hoppin db load` runs it on the other databases ([databases.md](databases.md)).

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

## Example (dry run)

```sh
hoppin replace-plan --table SALES.PUBLIC.SALES_DETAIL --month-column TARGET_MONTH \
  --columns TARGET_MONTH,SALE_DATE,AMOUNT --period this-month,last-month \
  'data/sales_detail_*.xlsx'
```

## Not yet implemented

- Bulk stage paths: Snowflake `PUT` + `COPY INTO`, PostgreSQL `COPY`, MySQL `LOAD DATA LOCAL INFILE`

Running on Snowflake (`hoppin replace --execute`), file hashes in the load history and `--skip-unchanged`: see [snowflake.md](snowflake.md).
