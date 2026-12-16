# Hoppin Roadmap

English | [Japanese](ROADMAP_ja.md)

Hoppin's core value, in priority order:

1. Easy Excel / CSV → Snowflake loads
2. Safe monthly / yearly replace of data
3. **CJK-first**: first-class support for Japanese, Chinese and Korean business data
4. Fast, low-memory processing in Rust
5. Compatibility that carries over existing Apache Hop assets

Items marked “(Hop pain point)” come from recurring problems in Apache Hop's issue tracker; see [docs/hop-pain-points.md](docs/hop-pain-points.md).

**0.2.0 is the first usable release**: read a Japanese Excel file, safely replace only the selected months in a Japanese-named Snowflake table, and check the result and load history.

## Status

Current version: 0.1.3 ([releases](https://github.com/kent-tokyo/hoppin/releases); crates.io: `hoppin`, `hoppin-core`, `hoppin-encoding`, `hoppin-csv`, `hoppin-excel`, `hoppin-db`, `hoppin-engine`, `hoppin-server`, `hoppin-snowflake`). Implemented: CSV reading in CJK encodings with detection, exact business number formats and type inference, Excel reading (including files Apache POI cannot read) and `.xlsx` output, `hoppin inspect` / `convert` / `doctor` / `serve`, period replace from CSV or Excel into Snowflake (`hoppin replace --execute`) and PostgreSQL / MySQL / MariaDB / SQLite (`hoppin db load`) with load fingerprints for `--skip-unchanged`, webhook notifications, a preview web UI (file inspection, five UI languages), an MCP server for AI clients (`hoppin mcp`). Next for 0.2.0: bulk Snowflake loads (PUT + COPY INTO).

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

## 0.1.0 — CSV and multilingual engine (released)

Carried over: speed comparison with Apache Hop on the baseline machine (Mac M4); `.hpl` / `.hwf` sample collection. The shared record model (`hoppin_core::data`) is in place.


- [x] Streaming CSV reader
- [x] UTF-8 and BOM
- [x] Shift_JIS / CP932, EUC-JP
- [x] GBK / GB18030 / Big5
- [x] EUC-KR / CP949
- [x] Encoding auto-detection
- [x] Report unmappable characters instead of dropping them
- [x] Optional full-width / half-width normalization
- [x] Japanese era date parsing (Reiwa, Heisei, ... in full or abbreviated as `R8.11`)
- [x] CJK correctness test suite (ja / zh-Hans / zh-Hant / ko fixtures, round-trip per encoding)
- [x] Delimiter detection
- [x] Type inference
- [x] Isolate and report malformed rows
- [x] Header detection and NULL handling
- [x] `hoppin inspect` (encoding, delimiter, rows, invalid rows, period, column types) and `hoppin convert` (re-encode with a reject file)
- [x] Benchmark harness (`benchmarks/run.sh`): 1M rows in about 1 s with 13 MB of memory on a cloud VM
- [x] Speed comparison with Apache Hop (Mac M4: 1M and 10M rows, see [benchmarks](benchmarks/README.md))
- [ ] Start Hop compatibility in parallel: internal data model design and `.hpl` / `.hwf` sample collection
- [x] Quoted fields with line breaks (RFC 4180); type inference never yields an unknown type (Hop pain point)
- [x] A file pattern that matches no file is an error by default; gzip input (Hop pain point)
- [x] Every reader (CSV, SQL files, later JSON / XML / HTTP) uses the same encoding setting; no platform-default encoding on any OS (Hop pain point)
- [x] Locale-independent parsing and output: UI language and OS locale never change number or date formats (Hop pain point)
- [x] Exact decimals (no floats, no scientific notation) (Hop pain point)
- [x] One null / empty-string rule, identical on every OS (Hop pain point)
- [x] Errors name the file, sheet, row and column (Hop pain point)
- [x] Golden-file regression tests for outputs and generated SQL (Hop pain point)
- [x] `hoppin doctor`: version, OS, available connectors (Hop pain point)

## 0.2.0 — Excel and Snowflake execution (first usable release)

- [x] Excel reader on Calamine, streaming with bounded memory (xlsx / xlsm / xlsb / xls / ods)
- [x] Read Excel files Apache POI (and so Hop) can't ([Excel compatibility](docs/excel-compat.md)):
  - [x] Strict OOXML `.xlsx`, `.xlsb`, Excel 95 (BIFF5) `.xls` with a code page option (CP932 / CP936 / CP949 / CP950)
  - [x] Large sheets without running out of memory; own size limits instead of POI's zip-bomb ratio check
  - [x] Japanese era and CJK date formats detected as dates (`ggge` era formats, `[$-411]`, `[$-1030411]`, `[DBNum1]`)
  - [x] `.xls` files that are really HTML, SpreadsheetML 2003 or CSV (detected from the content)
- [x] Password-protected workbooks (Hop parity): `.xlsx` / `.xlsm` / `.xlsb`, and `.xls` (RC4 and RC4 CryptoAPI, Excel's default `VelvetSweatshop` password without asking)
- [x] Furigana kept out of cell values; 1904 date system; ODS dates
- [x] Excel compatibility fixtures and tests (`fixtures/excel/`)
- [x] Sheet and header-row selection
- [x] Several sheets in one run (`--sheet all` or a list, with an optional sheet-name column), data start row, multi-row headers (joined as `Sales_Qty`)
- [x] Merged-cell fill, skipping hidden rows and columns, formula values as saved (and a warning when a tool saved none)
- [x] `hoppin convert` from Excel to CSV; outputs never overwrite the input, written to a temporary file and renamed
- [x] Memory limit for formats read whole (`.xls`, `.ods`, encrypted workbooks)
- [x] `.xlsx` output (on elixcee's streaming writer): engine sink and `hoppin convert … out.xlsx`, with date cells, column widths, a bold frozen header with a filter, and CJK default fonts
- [x] Keep Japanese / Chinese / Korean column names
- [x] Snowflake authentication and connection (key pair, OAuth or password, from environment variables; [Snowflake](docs/snowflake.md))
- [ ] Upload to stage
- [ ] `COPY INTO`
- [x] Execute monthly replace (`hoppin replace --execute`; [period replace](docs/period-replace.md): months, years, `this-month,last-month`, `last-N-months`, days (`today,yesterday`, `last-N-days`), `--on-missing skip|error|delete`)
- [x] Abort on failed checks, rollback, load history (file hash, run ID, `--skip-unchanged`)
- [x] Success / failure webhook notifications (Slack / Teams; [notifications](docs/notifications.md))
- [x] Always quote identifiers and keep their case (CJK and lowercase names) (Hop pain point)
- [ ] Compress before upload to stage; remove stage files on success, keep them on failure (configurable) (Hop pain point)
- [ ] Round-trip tests for `DATE`, `TIMESTAMP_NTZ / LTZ / TZ`, `BOOLEAN` and null (Hop pain point)
- [x] Close connections and roll back on every error path (Hop pain point)
- [ ] Secrets from environment variables, key-pair file or OS keychain; never written to files, history or logs (Hop pain point; environment variables and key-pair file done, OS keychain later)

## 0.2.x — PostgreSQL / MySQL / MariaDB

Runs in parallel with 0.2.0 and does not block it: the plans and safety rules are shared with Snowflake, so other databases come almost for free. See [Databases](docs/databases.md).

- [x] Load plans shared by every connector, per SQL dialect (`hoppin_core::sql`): period replace and append, stage checks, row count / total reconciliation, rollback, load history
- [x] Connections: `postgres://`, `mysql://`, `mariadb://` (TLS; MariaDB detected from the server version)
- [x] Destination: append and period replace (DELETE → INSERT in one transaction)
- [x] Source: table or query to any writer, exact decimals (`hoppin db export` to UTF-8 CSV)
- [x] CJK safety: UTF-8 / `utf8mb4` on the wire, MySQL strict mode (no silent truncation), `hoppin db check` (non-UTF-8 encodings, `utf8mb3` columns that cannot hold characters outside the BMP or emoji, collations that treat voiced and unvoiced kana as equal, non-InnoDB tables)
- [x] SQLite as a fourth backend (`sqlite:` URLs): local files, and the shared load scenarios run on every PR without a server
- [x] Tests against real PostgreSQL 17, MySQL 8.4 and MariaDB 11 in CI (service containers); the same 10 scenarios (replace, re-run, out-of-period abort, empty month abort, constraint and total-mismatch rollback, append, delete only, ...) on every backend
- [x] `hoppin db load` from CSV files (append and period replace), sharing the Snowflake command options incl. `--skip-unchanged` and webhooks and Excel files
- [ ] Faster bulk paths: PostgreSQL `COPY`, MySQL `LOAD DATA LOCAL INFILE`
- [ ] Later candidates: SQL Server, Oracle

## 0.3.0 — Python and automation

- [ ] PyO3 + maturin
- [ ] Python API
- [ ] DataFrame integration
- [ ] Scheduled runs
- [x] MCP server for AI clients (`hoppin mcp`): inspect, convert, dry runs; loads only with `--allow-execute`
- [ ] JSON output of run results
- [ ] Retry and re-run
- [ ] One documented variable precedence (CLI > env var > environment file > project > default) and `${VAR:-default}`; undefined variables are errors (Hop pain point)
- [ ] `hoppin vars`: show every resolved value and its source, secrets masked (Hop pain point)
- [ ] Exit codes for success / partial failure / failure; no silent failures (load history or webhook errors are reported) (Hop pain point)

## 0.4.0 — Web UI

A preview is available now: `hoppin serve` (and `start-hoppin.bat` on Windows) inspects a dropped CSV / TSV file.

- [x] Drag and drop
- [x] Data preview
- [ ] Detect and fix mojibake
- [ ] Column mapping
- [ ] Snowflake connection settings
- [ ] Confirmation screen for replace targets
- [ ] Run history and errors
- [x] Japanese, English, Simplified Chinese, Traditional Chinese, Korean
- [ ] Preview, file listing and git status run in the background with progress and cancel; preview row limit pushed to the source (Hop pain point)
- [ ] Validation errors shown inline, never blocking the UI (Hop pain point)

## 0.5.0+ — Apache Hop compatibility

- [ ] Read `.hpl`
- [ ] Read `.hwf`
- [ ] Convert standard transforms
- [ ] Migrate variables and parameters
- [ ] List unsupported features (migration report)
- [ ] Compare results before and after migration
- [ ] Measure compatibility rate automatically
- [ ] Test against `.hpl` / `.hwf` samples from several Hop 2.x versions, including sub-pipeline parameter passing (Hop pain point)

## 0.6.0 — Incremental sync and schema evolution

- [ ] Load strategies: Append, Replace, Period Replace, Upsert, Merge
- [ ] Incremental sync (only new or changed files / rows)
- [ ] Schema evolution (new columns, type changes) with a confirmation step

## 1.0.0 — Production readiness

Production operation, performance tuning, failure recovery and distribution (single binary, Docker).

- [ ] Minimal non-root Docker image, scanned in CI (Hop pain point)
- [ ] Graceful shutdown on SIGTERM (finish or roll back the current load), health and readiness endpoints (Hop pain point)
- [ ] Structured JSON logs with a per-run level; OpenTelemetry export (Hop pain point)
- [ ] Deadlock-free lookups and joins by design (Hop pain point)
- [ ] Behaviour changes only in minor releases, always in the CHANGELOG (Hop pain point)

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

First measurement (2026-12-16, Hoppin 0.1.0 vs Hop 2.20, `benchmarks/README.md`): CSV 1M rows 2.6–3.6× (met), CSV 10M rows 1.0–1.8× (**not met**; needs a faster read path and parallel decode), peak memory under 2 % of Hop (met).

Second measurement (2026-12-16, after the three-thread read path, #39 / #40; Mac M4): CSV 10M rows 4.0–5.8× read and 5.0–5.3× convert (met), about 9 MiB peak memory, converted files byte-identical.
