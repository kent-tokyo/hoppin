# Databases: PostgreSQL, MySQL, MariaDB, SQL Server, Oracle, SQLite

English | [日本語](databases.ja.md)

Hoppin reads from and loads into PostgreSQL, MySQL, MariaDB, SQL Server, Oracle and SQLite with the same plans and safety rules as Snowflake (`hoppin_core::sql`).

| | PostgreSQL | MySQL | MariaDB | SQL Server | Oracle |
|---|---|---|---|---|---|
| URL | `postgres://user:pass@host:5432/db` | `mysql://user:pass@host:3306/db` | `mariadb://...` or `mysql://...` | `sqlserver://user:pass@host:1433/db` | `oracle://user:pass@host:1521/SERVICE` |
| Tested in CI | 17 | 8.4 | 11 | 2022 | 23ai Free |
| Identifiers | `"売上明細"` | `` `売上明細` `` | `` `売上明細` `` | `[売上明細]` | `"売上明細"`; `sales` → `"SALES"` |
| Stage table | `TEMPORARY`, not schema-qualified | `TEMPORARY`, same database | same as MySQL | `#` temporary table | global temporary table, dropped after the load |

SQL Server (2016 or later, Azure SQL): `mssql://` also works. URL options: `trust_server_certificate=true` (a server with a self-signed certificate, such as a new install or the Docker image), `encrypt=true|false|off`, `instance=NAME`. Only SQL Server sign-in (user and password) is supported. Text is always sent as Unicode (`N'...'` literals, `nvarchar` parameters), so it reaches `nvarchar` columns intact; a `varchar` column keeps only the characters of its collation's code page (others become `?`), which `hoppin db check --table` reports. `--create` makes text columns `nvarchar`. Transactions run with `XACT_ABORT ON`. Rows are loaded 20,000 at a time as one JSON parameter read with `OPENJSON` (1M rows in about 8 s on a local server).

Oracle (19c or later; 23ai Free in CI): the last part of the URL is the service name (`FREEPDB1`, `ORCLPDB1`), not a SID. Hoppin talks to the server directly (no Oracle Client install). A lower-case name without quotes, such as `sales` or `sales_注文`, means the table Oracle made from an unquoted name (`SALES`, `SALES_注文`); a mixed-case name (`Sales`) is used exactly. `--create` makes text columns `VARCHAR2(n CHAR)` (character lengths, so 20 Japanese characters fit `VARCHAR2(20 CHAR)`), long text `CLOB` and numbers `NUMBER(p,s)`. `hoppin db check` reports a database character set other than `AL32UTF8` and `VARCHAR2` columns sized in bytes. Oracle stores an empty string as `NULL`. Numbers keep their declared scale when read (`NUMBER(14,2)` gives `1234.50`). Rows are sent 10,000 at a time as one array `INSERT` (1M rows in about 21 s on a local server).

Oracle timestamps with a time zone are read as text with their offset: `TIMESTAMP WITH TIME ZONE` keeps the offset stored with each value (`2026-12-26 17:00:00+09:00`; a region name such as `Asia/Tokyo` becomes its offset), and `TIMESTAMP WITH LOCAL TIME ZONE` is read as UTC (`2026-12-26 08:00:00+00:00`). Incremental loads compare these values by the moment they name. They load into columns that keep a time zone or text. A `TIMESTAMP` or `DATETIME` column without one stops the load (SQL Server `datetime2` instead keeps the clock time and drops the offset), so convert in the query, for example `CAST(updated_at AT TIME ZONE 'Asia/Tokyo' AS TIMESTAMP) AS updated_at`.

SQLite: `sqlite://売上.db` (or `sqlite://売上.db?mode=rwc` to create it), tested on every PR. It keeps `DECIMAL` as floating point, so totals are compared to 6 decimal places, and an amount that a binary double would change (`99999999999999.99` reads back as `…98`) is refused; it does not enforce `VARCHAR` lengths.

## Compatible databases

These speak the PostgreSQL or MySQL protocol, so they use the same steps and commands. They are not tested in CI.

| Database | URL | Limits |
|---|---|---|
| CockroachDB | `cockroachdb://user:pass@host:26257/db` | Loads with multi-row `INSERT` (its `COPY` cuts long text and extra decimals without an error). Incremental loads with `lookback` and recovery are not verified |
| YugabyteDB | `yugabytedb://user:pass@host:5433/db` | None found in basic loads and incremental loads |
| TiDB | `tidb://user:pass@host:4000/db` | Incremental loads that must be applied exactly once (`lookback`, reconciliation) are not supported |

Put the URL in `HOPPIN_DB_URL` to keep the password out of your shell history.

## Commands

```sh
export HOPPIN_DB_URL='mysql://loader:secret@db.example:3306/sales'
hoppin db check --table 売上明細          # CJK and transaction checks; exit 1 on errors
hoppin db export --table 売上明細 -o 売上明細.csv --bom   # UTF-8 CSV that Excel opens correctly
hoppin db export --query 'SELECT * FROM 売上明細 WHERE 対象月 = 202611'
```

Load CSV files with `hoppin db load`. Period replace takes the same options as `hoppin replace` (`--period`, `--on-missing`, `--sum-columns`, `--skip-unchanged`, `--notify`, ...); `--mode append` inserts every row. Without `--execute` it prints the plan in the database's own SQL:

```sh
hoppin db load --table 売上明細 --month-column 対象月 --columns 対象月,売上日,店舗,金額 \
  --sum-columns 金額 --period this-month,last-month --execute 売上明細表_*.csv
hoppin db load --mode append --table 売上明細 --columns 対象月,売上日,店舗,金額 --execute 追加分.csv
```

The load history table defaults to `hoppin_load_history` next to the target and records file names, SHA-256 hashes, months, row count and status.

Values are converted to the target's column types before they are loaded (types read from `information_schema`, or `pragma_table_info` on SQLite):

| Column type | Accepted | Stops the load |
|---|---|---|
| `DECIMAL(p,s)` / `NUMERIC` | `1,234.00`, `▲234`, `△5`, `(234)`, `¥1,234`, `1234-` | text that is not a number; more decimal places than `s` (`1.005` into `DECIMAL(16,2)`, which PostgreSQL and MySQL would round); more digits than `p - s` |
| integer types | the same, without decimal places | `1.5` |
| `DATE` / `DATETIME` / `TIMESTAMP` | `2026-11-04`, `2026/11/04`, `20261104`, `2026年11月4日`, `令和8年11月4日`, `R8.11.4` | anything else; more decimal places of a second than the column keeps (`23:59:59.7` into MySQL `DATETIME`, which would round it to the next day; SQL Server `datetime2` is not checked and rounds) |
| text and other types | loaded as is (`0001` keeps its zeros) | — |

The error names the file, row and column, and nothing has been changed yet. Every digit of a CSV value counts: trailing zeros past the scale are dropped (`12345678901234.560` → `12345678901234.56`), anything else that would be rounded is refused (`12345678901234.567`, `0.30000000000000004`). Excel number cells are read as Excel shows them (15 significant digits). `--encoding ENC` and `--null VALUE` (repeatable) set how CSV files are read.

## Copying between databases

`hoppin db copy` copies a table or query from one database to another in one transaction (PostgreSQL uses `COPY`). `--create` creates a missing target table with types mapped for the target: `NUMERIC(14,2)` stays exact, `VARCHAR(20)` keeps its length, MySQL tables get `utf8mb4` with a binary collation (so ハ and パ stay different), and `--keys` become the primary key. With `--query` the source types come from the result, so decimals are created without precision (`NUMERIC`, or `DECIMAL(65,30)` on MySQL); copy with `--table` to keep them.

```sh
export HOPPIN_DB_FROM_URL='mysql://etl:secret@shop:3306/shop'
export HOPPIN_DB_TO_URL='postgres://etl:secret@dwh:5432/dwh'
hoppin db copy --table 注文 --to-table raw.注文 --create --keys 注文番号
# Then every hour: only rows changed since the last run, by key.
hoppin db copy --table 注文 --to-table raw.注文 --mode upsert --keys 注文番号 \
  --incremental 更新日時 --state 注文.state.json
```

`--truncate`, `--mode upsert|update|delete`, `--keys`, `--update` and `--incremental` work as in a pipeline's `db-input` / `db-output` steps (see [pipelines](pipelines.md)); `--full` reads everything once. 1M rows from MySQL 8.0 to PostgreSQL 16 on one machine take about 4 seconds.

For pipeline loads that can resume after an interruption, see [Recoverable database runs](recoverable-runs.md). The guide covers append recovery, rejected-row replay, and atomic incremental loads for PostgreSQL, SQLite and supported MySQL configurations.

## Period replace

Same steps on every database:

1. `CREATE TABLE IF NOT EXISTS` the load history table.
2. MySQL / MariaDB only: stop if the target is not InnoDB (MyISAM cannot roll back a failed delete).
3. Create a temporary stage table like the target and insert the source rows.
4. Stop if the stage has rows outside the selected months, or a selected month has no rows.
5. For each `--sum-columns` column, stop if the stage total differs from the exact total read from the files (computed in Hoppin as a 128-bit decimal, never floating point).
6. One transaction: `DELETE` the months, `INSERT` from the stage, check row counts and totals of the chosen sum columns, write the history row, `COMMIT`. Any failure rolls back and is recorded in the history as `failed`.

## CJK pitfalls Hoppin handles

- **MySQL `utf8` is `utf8mb3`**: it cannot store 4-byte characters such as 𠮷 (吉野家's 吉), 𩸽, many Chinese names in CJK Extension B, or emoji. Hoppin always talks `utf8mb4` and `hoppin db check` lists table columns that are not `utf8mb4`.
- **Silent truncation**: MySQL without strict mode cuts a 21-character name into `VARCHAR(20)` or turns 𠮷 into `?` with only a warning. Hoppin turns strict mode on for its session, so these are errors and the load rolls back.
- **Loose collations**: `utf8mb4_0900_ai_ci` (MySQL default), `utf8mb4_uca1400_ai_ci` (MariaDB default) and `utf8mb4_unicode_ci` treat ハ = パ, あ = ア and ｱ = ア as equal; `general_ci` / `unicode_ci` on MySQL also treat 🍣 = 🍺. Period replace compares `YYYYMM` digits and is not affected, but UNIQUE keys and lookups on Japanese text are; use `utf8mb4_bin` (or `utf8mb4_ja_0900_as_cs_ks` on MySQL) where exact matches matter.
- **PostgreSQL encodings**: a `SQL_ASCII` database accepts any bytes, so mixed Shift_JIS and UTF-8 goes in unnoticed; `EUC_JP` cannot store Korean or 𠮷. `hoppin db check` warns about both.
- **SQLite column types**: a column can hold numbers and text side by side, and `1` and `'1'` then compare as different. `hoppin db check --table` lists such columns.
- **Identifier length**: PostgreSQL allows 63 bytes (21 Japanese characters), MySQL 64 characters. Stage tables use a short hashed name so long Japanese table names still work.
- **Literals**: PostgreSQL strings keep backslashes (`C:\data\売上.csv`); MySQL doubles them. Hoppin sets `standard_conforming_strings = on` and turns MySQL's `NO_BACKSLASH_ESCAPES` off so its quoting is always right.

## Reading

Binary columns (`BLOB`, `VARBINARY`, `bytea`) read as `0x...` text and are written back as bytes, so copies keep them; to read text stored in one, cast it in the query. MySQL `BIT` reads as a number.

`NUMERIC` / `DECIMAL` values stay exact digits (never floating point), `DATE` / `TIMESTAMP` / `DATETIME` become dates, and anything else (`TIMESTAMPTZ`, `JSON`, `UUID`, ...) is kept as the database's own text. Values that do not fit their type, such as MySQL `0000-00-00` or PostgreSQL `infinity`, are kept as text rather than dropped.
