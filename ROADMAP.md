# Hoppin Roadmap

English | [日本語](ROADMAP_ja.md)

Hoppin's core value, in priority order:

1. Easy Excel / CSV → Snowflake loads
2. Safe monthly / yearly replace of data
3. **CJK-first**: first-class support for Japanese, Chinese and Korean business data
4. Fast, low-memory processing in Rust
5. Compatibility that carries over existing Apache Hop assets

**0.2.0 is the first usable release**: read a Japanese Excel file, safely replace only the selected months in a Japanese-named Snowflake table, and check the result and load history.

## Status

Current version: 0.0.3 ([releases](https://github.com/kent-tokyo/hoppin/releases); crates.io: `hoppin`, `hoppin-core`, `hoppin-snowflake`). Implemented: workspace and CI, period parsing and the period-replace SQL plan (dry run, `hoppin replace-plan`) with its safety checks, webhook notifications. Loading data (CSV / Excel / Snowflake execution) is not implemented yet.

## 0.0.2 — Fix the current implementation (released)

- [x] Resolve the `--on-missing delete` conflict (separate the periods to delete from the periods that require input)
- [x] Define how multiple files for the same month are handled
- [x] Time-zone boundary tests
- [x] More tests for Japanese / Chinese identifiers
- [x] Regression tests for SQL generation
- [x] Clean up Cargo warnings

## 0.0.3 — Safety fixes (released)

- [x] A file whose month can't be read is not treated as a missing month; stop if every input is unreadable
- [x] A run that would only delete data needs `--allow-delete-all`
- [x] The same file given twice is loaded once
- [x] Plan generation fails if the period column is not loaded
- [x] Unique run id per execution

## 0.1.0 — CSV and multilingual engine

- [x] Streaming CSV reader
- [x] UTF-8 and BOM
- [x] Shift_JIS / CP932, EUC-JP
- [x] GBK / GB18030 / Big5
- [x] EUC-KR / CP949
- [x] Encoding auto-detection
- [x] Report unmappable characters instead of dropping them
- [x] Optional full-width / half-width normalization
- [x] Japanese era date parsing (e.g. 令和8年11月)
- [x] CJK correctness test suite (ja / zh-Hans / zh-Hant / ko fixtures, round-trip per encoding)
- [x] Delimiter detection
- [x] Type inference
- [x] Isolate and report malformed rows
- [x] Header detection and NULL handling
- [x] `hoppin inspect` (encoding, delimiter, rows, invalid rows, period, column types) and `hoppin convert` (re-encode with a reject file)
- [x] Benchmark harness (`benchmarks/run.sh`): 1M rows in about 1 s with 13 MB of memory on a cloud VM
- [ ] Speed comparison with Apache Hop
- [ ] Start Hop compatibility in parallel: internal data model design and `.hpl` / `.hwf` sample collection

## 0.2.0 — Excel and Snowflake execution (first usable release)

- [ ] Excel reader on Calamine, streaming with bounded memory (xlsx / xlsm / xlsb / xls / ods)
- [ ] Read Excel files Apache POI (and so Hop) can't ([Excel compatibility](docs/excel-compat.md)):
  - [ ] Strict OOXML `.xlsx`, `.xlsb`, Excel 95 (BIFF5) `.xls` with a code page option (CP932 / CP936 / CP949 / CP950)
  - [ ] Large sheets without running out of memory; own size limits instead of POI's zip-bomb ratio check
  - [ ] Japanese era and CJK date formats detected as dates (`ggge"年"`, `[$-411]`, `[$-1030411]`, `[DBNum1]`)
  - [ ] `.xls` files that are really HTML, SpreadsheetML 2003 or CSV (detected from the content)
- [ ] Password-protected workbooks (Hop parity)
- [ ] Furigana kept out of cell values; 1904 date system; ODS dates
- [ ] Excel compatibility fixtures and tests (`fixtures/excel/`)
- [ ] Sheet and header-row selection
- [ ] Keep Japanese / Chinese / Korean column names
- [ ] Snowflake authentication and connection
- [ ] Upload to stage
- [ ] `COPY INTO`
- [ ] Execute monthly replace ([period replace](docs/period-replace.ja.md): months, years, `this-month,last-month`, `last-N-months`, `--on-missing skip|error|delete`)
- [ ] Abort on failed checks, rollback, load history (file hash, run ID)
- [ ] Success / failure webhook notifications (Slack / Teams; in progress)

## 0.2.x — PostgreSQL / MySQL / MariaDB

Runs in parallel with 0.2.0 and does not block it: the plans and safety rules are shared with Snowflake, so other databases come almost for free. See [Databases](docs/databases.md).

- [x] Load plans shared by every connector, per SQL dialect (`hoppin_core::sql`): period replace and append, stage checks, row count / total reconciliation, rollback, load history
- [x] Connections: `postgres://`, `mysql://`, `mariadb://` (TLS; MariaDB detected from the server version)
- [x] Destination: append and period replace (DELETE → INSERT in one transaction)
- [x] Source: table or query to any writer, exact decimals (`hoppin db export` to UTF-8 CSV)
- [x] CJK safety: UTF-8 / `utf8mb4` on the wire, MySQL strict mode (no silent truncation), `hoppin db check` (non-UTF-8 encodings, `utf8mb3` columns that cannot hold 𠮷 or emoji, collations where ハ = パ, non-InnoDB tables)
- [x] Tests against real PostgreSQL 17, MySQL 8.4 and MariaDB 11 in CI (service containers)
- [ ] `hoppin db load` from CSV / Excel files (append and period replace), sharing the Snowflake command options
- [ ] Faster bulk paths: PostgreSQL `COPY`, MySQL `LOAD DATA LOCAL INFILE`
- [ ] Later candidates: SQL Server, Oracle

## 0.3.0 — Python and automation

- [ ] PyO3 + maturin
- [ ] Python API
- [ ] DataFrame integration
- [ ] Scheduled runs
- [ ] JSON output of run results
- [ ] Retry and re-run

## 0.4.0 — Web UI

- [ ] Drag and drop
- [ ] Data preview
- [ ] Detect and fix mojibake
- [ ] Column mapping
- [ ] Snowflake connection settings
- [ ] Confirmation screen for replace targets
- [ ] Run history and errors
- [ ] Japanese, English, Simplified Chinese, Traditional Chinese, Korean

## 0.5.0+ — Apache Hop compatibility

- [ ] Read `.hpl`
- [ ] Read `.hwf`
- [ ] Convert standard transforms
- [ ] Migrate variables and parameters
- [ ] List unsupported features (migration report)
- [ ] Compare results before and after migration
- [ ] Measure compatibility rate automatically

## 0.6.0 — Incremental sync and schema evolution

- [ ] Load strategies: Append, Replace, Period Replace, Upsert, Merge
- [ ] Incremental sync (only new or changed files / rows)
- [ ] Schema evolution (new columns, type changes) with a confirmation step

## 1.0.0 — Production readiness

Production operation, performance tuning, failure recovery and distribution (single binary, Docker).

## Benchmark targets

Targets, not measurements. Tracked continuously from early development; baseline machine: Mac M4 / 16 GB.

| Metric | Target |
|---|---|
| CLI startup | ≤ 100 ms |
| Server startup | ≤ 1 s |
| Idle server memory | ≤ 80 MB |
| CSV, 1M rows | ≥ 2× Apache Hop |
| CSV, 10M rows | ≥ 3× Apache Hop |
| Excel, 100k rows | ≥ 1.5× Apache Hop |
| Peak memory | ≤ 50% of Apache Hop |
| Memory for a simple 10 GB CSV conversion | ≤ 512 MB |
| CJK correctness: value match (ja / zh / ko) | 100% |
| CJK correctness: mojibake or dropped characters | 0 |
| Row-count match after Snowflake load | 100% |
| Unintended duplicates on re-run | 0 |

For Snowflake, measure local conversion, transfer and Snowflake-side processing time separately.
