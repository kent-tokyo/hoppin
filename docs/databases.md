# Databases: PostgreSQL, MySQL, MariaDB, SQLite

English | [日本語](databases.ja.md)

Hoppin reads from and loads into PostgreSQL, MySQL, MariaDB and SQLite with the same plans and safety rules as Snowflake (`hoppin_core::sql`).

| | PostgreSQL | MySQL | MariaDB |
|---|---|---|---|
| URL | `postgres://user:pass@host:5432/db` | `mysql://user:pass@host:3306/db` | `mariadb://...` or `mysql://...` |
| Tested in CI | 17 | 8.4 | 11 |
| Identifiers | `"売上明細"` | `` `売上明細` `` | `` `売上明細` `` |
| Stage table | `TEMPORARY`, not schema-qualified | `TEMPORARY`, same database | same as MySQL |

SQLite: `sqlite://売上.db` (or `sqlite://売上.db?mode=rwc` to create it), tested on every PR. It keeps `DECIMAL` as floating point, so totals are compared to 6 decimal places and amounts beyond 15 significant digits lose precision; it does not enforce `VARCHAR` lengths.

Put the URL in `HOPPIN_DB_URL` to keep the password out of your shell history.

## Commands

```sh
export HOPPIN_DB_URL='mysql://loader:secret@db.example:3306/sales'
hoppin db check --table 売上明細          # CJK and transaction checks; exit 1 on errors
hoppin db export --table 売上明細 -o 売上明細.csv --bom   # UTF-8 CSV that Excel opens correctly
hoppin db export --query 'SELECT * FROM 売上明細 WHERE 対象月 = 202611'
```

Loading files from the command line (`hoppin db load`, append and period replace) follows once Snowflake execution lands, with the same options as `hoppin replace-plan`. The library API (`hoppin_core::sql::plan_replace` / `plan_append` + `run_plan` on `hoppin_db::Db`) is available now.

## Period replace

Same steps on every database:

1. `CREATE TABLE IF NOT EXISTS` the load history table.
2. MySQL / MariaDB only: stop if the target is not InnoDB (MyISAM cannot roll back a failed delete).
3. Create a temporary stage table like the target and insert the source rows.
4. Stop if the stage has rows outside the selected months, or a selected month has no rows.
5. One transaction: `DELETE` the months, `INSERT` from the stage, check row counts and totals of the chosen sum columns, write the history row, `COMMIT`. Any failure rolls back and is recorded in the history as `failed`.

## CJK pitfalls Hoppin handles

- **MySQL `utf8` is `utf8mb3`**: it cannot store 4-byte characters such as 𠮷 (吉野家's 吉), 𩸽, many Chinese names in CJK Extension B, or emoji. Hoppin always talks `utf8mb4` and `hoppin db check` lists table columns that are not `utf8mb4`.
- **Silent truncation**: MySQL without strict mode cuts a 21-character name into `VARCHAR(20)` or turns 𠮷 into `?` with only a warning. Hoppin turns strict mode on for its session, so these are errors and the load rolls back.
- **Loose collations**: `utf8mb4_0900_ai_ci` (MySQL default), `utf8mb4_uca1400_ai_ci` (MariaDB default) and `utf8mb4_unicode_ci` treat ハ = パ, あ = ア and ｱ = ア as equal; `general_ci` / `unicode_ci` on MySQL also treat 🍣 = 🍺. Period replace compares `YYYYMM` digits and is not affected, but UNIQUE keys and lookups on Japanese text are; use `utf8mb4_bin` (or `utf8mb4_ja_0900_as_cs_ks` on MySQL) where exact matches matter.
- **PostgreSQL encodings**: a `SQL_ASCII` database accepts any bytes, so mixed Shift_JIS and UTF-8 goes in unnoticed; `EUC_JP` cannot store Korean or 𠮷. `hoppin db check` warns about both.
- **Identifier length**: PostgreSQL allows 63 bytes (21 Japanese characters), MySQL 64 characters. Stage tables use a short hashed name so long Japanese table names still work.
- **Literals**: PostgreSQL strings keep backslashes (`C:\data\売上.csv`); MySQL doubles them. Hoppin sets `standard_conforming_strings = on` and turns MySQL's `NO_BACKSLASH_ESCAPES` off so its quoting is always right.

## Reading

`NUMERIC` / `DECIMAL` values stay exact digits (never floating point), `DATE` / `TIMESTAMP` / `DATETIME` become dates, and anything else (`TIMESTAMPTZ`, `JSON`, `UUID`, ...) is kept as the database's own text. Values that do not fit their type, such as MySQL `0000-00-00` or PostgreSQL `infinity`, are kept as text rather than dropped.
