# Snowflake: connection and execution

English | [日本語](snowflake.ja.md)

`hoppin replace … --execute` runs a period replace plan ([period-replace.md](period-replace.md)) on Snowflake. Without `--execute` it only prints the SQL (dry run).

## Connection settings (environment variables)

Credentials are never written in job definitions or the repository; they come from environment variables.

| Variable | Meaning |
|---|---|
| `HOPPIN_SNOWFLAKE_ACCOUNT` | Account identifier (e.g. `myorg-myaccount`) |
| `HOPPIN_SNOWFLAKE_USER` | User name |
| `HOPPIN_SNOWFLAKE_PRIVATE_KEY_PATH` | Private key for key-pair authentication (PKCS#8 PEM). **Recommended for scheduled runs** |
| `HOPPIN_SNOWFLAKE_PRIVATE_KEY_PASSPHRASE` | Passphrase of an encrypted private key |
| `HOPPIN_SNOWFLAKE_OAUTH_TOKEN` | OAuth access token |
| `HOPPIN_SNOWFLAKE_PASSWORD` | Password authentication (for interactive use, since MFA may be required) |
| `HOPPIN_SNOWFLAKE_ROLE` / `_WAREHOUSE` / `_DATABASE` / `_SCHEMA` | Session defaults |
| `HOPPIN_SNOWFLAKE_QUERY_TIMEOUT_SECS` | Time limit per statement (default 600 seconds) |

Authentication uses the first one configured, in this order: key pair, OAuth, password.

## Required privileges

The role needs:

- `USAGE` on the warehouse
- `USAGE` on the database and schema, `CREATE TABLE` in the schema (for the stage table and the load history table)
- `SELECT`, `INSERT` and `DELETE` on the target table

## What a run does

1. Creates the load history table if it does not exist
2. Creates a temporary table shaped like the target and fills it with the file rows by batched `INSERT`
3. Checks: rows outside the period, months with no rows, and whether each `--sum-columns` total equals the exact total read from the files. On any problem it stops without touching the target table
4. In one transaction: `DELETE` the selected months → `INSERT` from the temporary table → **reconcile row counts and `--sum-columns` totals** (files = stage = target) → record the load history → `COMMIT`
5. On any failure: `ROLLBACK`, and record `status = 'failed'` with the error in the load history
6. With `--notify` and related options, send the result to a webhook ([notifications.md](notifications.md))

CSV columns are matched to `--columns` by the header names (column order does not matter). A single unreadable row stops the load. In `--sum-columns` columns, amounts written as `1,234`, `▲234`, `(234)` or `¥1,234` are loaded as numbers (Snowflake would reject them as they are), and any other text stops the load. Totals are computed as 128-bit decimals, never floating point.

Excel files are matched by column name too, and read with the same options as `hoppin inspect`: `--sheet` (name or number, default the first sheet), `--header-row` (the default `auto` skips title rows to find the header), `--header-rows`, `--data-start`, `--merged fill`, `--skip-hidden`, `--password-env` and so on. Date cells are loaded as `YYYY-MM-DD` (`YYYY-MM-DD HH:MM:SS` with a time); an error cell such as `#N/A` stops the load. CSV and Excel files can be mixed. These settings are part of the load fingerprint, so changing the sheet or the header row reloads even with `--skip-unchanged`.

## Re-runs (`--skip-unchanged`)

The load history records the SHA-256 of every file read (`source_hashes`) and a fingerprint of the whole load (`fingerprint`), built from:

- the target table, the period column (kind and name), the loaded columns and the sum columns
- the months loaded and the months deleted (including months deleted without new data by `--on-missing delete`)
- each file's path and SHA-256, and the file reading settings

With `--skip-unchanged`, Hoppin reads the load history first and exits without doing anything only when the **latest successful load** into the target has the same fingerprint (reported as a success, with `unchanged: true`).

- If any file changes by even one byte, the replace runs as usual
- If the latest successful load covered other months (for example a whole-year load), the replace runs
- Failed loads are not compared (a failure is always followed by a real run)
- With the same files but different months to delete (for example `--on-missing skip` last time, `delete` this time), the replace runs

File hashes are computed before the run only with `--skip-unchanged`; otherwise they are computed while the files are read for the load, so no file is read twice. A load history table created by Hoppin 0.1.0 gets the `fingerprint` column added on the next run.

This avoids needless replaces on days when a daily `this-month,last-month` job finds no updated file.

## Example

```sh
export HOPPIN_SNOWFLAKE_ACCOUNT=myorg-myaccount
export HOPPIN_SNOWFLAKE_USER=HOPPIN_LOADER
export HOPPIN_SNOWFLAKE_PRIVATE_KEY_PATH=~/.ssh/hoppin_rsa_key.p8
export HOPPIN_SNOWFLAKE_WAREHOUSE=LOAD_WH

hoppin replace --execute --table SALES.PUBLIC.SALES_DETAIL --month-column TARGET_MONTH \
  --columns TARGET_MONTH,SALE_DATE,CUSTOMER,AMOUNT --sum-columns AMOUNT \
  --period this-month,last-month --notify-failure https://hooks.slack.com/services/… \
  'data/sales_detail_*.csv'
```

Japanese, Chinese and Korean table and column names work as they are; identifiers are always quoted.

## Current limits

- Inputs: CSV / TSV / TXT (also gzip-compressed, such as `.csv.gz`) and Excel (`.xlsx` / `.xlsm` / `.xlsb` / `.xls` / `.ods`)
- The stage is filled by batched `INSERT` into a temporary table. One `INSERT` holds at most 16,000 bound values (2,000 rows of 8 columns, 320 rows of 50 columns) and at most Snowflake's limit of 16,384 rows. A bulk path with `PUT` + `COPY INTO` comes later
