# Database load tests

`python3 benchmarks/load/load_tests.py ROWS` (build with
`cargo build --release -p hoppin` first) loads a generated CSV into a table
named `売上明細` with Chinese column names (`订单号` BIGINT primary key,
`客户` text with Japanese, Chinese, Korean and `𠮷`, `金额` DECIMAL(18,4)
including ±99,999,999,999,999.9999, `日期` DATE) through
`csv-input → cast → db-output` with `truncate = true`, then checks:

| Test | Passes when |
|---|---|
| load | row count and the exact `SUM(金额)` match the CSV |
| duplicates | an upsert with the same key twice stops with "more than once" and the table is unchanged |
| abort | a reload killed (SIGKILL) halfway leaves the old rows, count and total unchanged |
| incremental | `incremental = "订单号"` reads every row, then 0 on a rerun, then only the 3 rows added |

SQLite always runs; PostgreSQL, MySQL, SQL Server and Oracle run when their
`HOPPIN_TEST_*_URL` is set. Peak memory is the hoppin process's maximum RSS.

Cloud VM (4 vCPU, 16 GB), databases on the same VM (PostgreSQL 16,
MySQL 8.0, SQL Server 2022 and Oracle 23ai Free in Docker), 2026-12-17.
Every test passed. Load time includes the stage table and the truncate in
one transaction; incremental time is the three runs together.

1,000,000 rows:

| Database | Load | Peak memory | Abort (killed at) | Incremental (3 runs) |
|---|---:|---:|---:|---:|
| SQLite | 2.6 s | 43 MB | 1.3 s | 22.3 s |
| PostgreSQL | 7.4 s | 49 MB | 3.7 s | 3.5 s |
| MySQL | 13.8 s | 43 MB | 6.9 s | 2.3 s |
| SQL Server | 13.2 s | 60 MB | 6.6 s | 5.0 s |
| Oracle | 7.7 s | 48 MB | 3.9 s | 5.1 s |

10,000,000 rows (PostgreSQL and SQLite):

| Database | Load | Peak memory | Abort (killed at) | Incremental (3 runs) |
|---|---:|---:|---:|---:|
| SQLite | 25.4 s | 42 MB | 12.7 s | 143.7 s |
| PostgreSQL | 49.3 s | 50 MB | 24.7 s | 25.6 s |

Memory stays flat from 1M to 10M rows. Notes:

- SQLite stores `DECIMAL` as a floating-point number, so its own `SUM` over
  10M rows is off in the fifth decimal place; the script compares SQLite
  totals rounded to 4 places. Use PostgreSQL, MySQL, SQL Server or Oracle
  when amounts must add up exactly in the database.
- Reading from SQLite is slow (about 7 s per 1M rows): the driver hands rows
  over one at a time from its own thread. Writing is not affected.
- Found by these tests and fixed: an upsert into MySQL with a key twice in
  the input showed MySQL's duplicate-entry error for the stage table instead
  of saying which rows to fix.
