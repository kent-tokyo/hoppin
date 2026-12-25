# Roadmap history

English | [Japanese](roadmap-history.ja.md)

Earlier status notes, the priorities set after v0.8.4, and the checklists of released work. The current plan is the [roadmap](../../ROADMAP.md).

## Status

Current version: 0.8.17 ([releases](https://github.com/kent-tokyo/hoppin/releases); crates.io: `hoppin`, `hoppin-core`, `hoppin-encoding`, `hoppin-csv`, `hoppin-excel`, `hoppin-db`, `hoppin-engine`, `hoppin-hop`, `hoppin-server`, `hoppin-snowflake`). Implemented: CSV reading in CJK encodings with detection, exact business number formats and type inference, Excel reading (including files Apache POI cannot read) and `.xlsx` writing, `hoppin inspect` / `convert` / `doctor` / `serve`, period replace from CSV or Excel into Snowflake (`hoppin replace --execute`) and PostgreSQL / MySQL / MariaDB / SQLite (`hoppin db load`) with load fingerprints for `--skip-unchanged`, webhook notifications, a preview web UI (file inspection, five UI languages), an MCP server for AI clients (`hoppin mcp`). New in 0.3.0: column mapping on load, European encodings and number / date formats, a change guard for period replace (`--max-change`), Apache Hop project analysis, import and output comparison (`hoppin hop analyze` / `import` / `compare`), pipeline definition files (`hoppin run`) and the graph engine (branches, merges, error routes, parallel steps). Phases 0–2 shipped together in 0.3.0 (published as 0.3.1, since 0.3.0 could not be published); there is no 0.2.0. New in 0.3.1: expressions with `calc`, `map` and `if-null` steps, `sort`, `group-by` and `unique` with spill to disk (Phase 3). New in 0.4.0 (Phase 3): `join`, `lookup`, `db-lookup`, `switch`, `append`, `validate`, `sequence`, `split`, `split-rows`, `pivot`, `unpivot`, `window` (lag / lead) and `diff`, each imported from its Apache Hop transform. New in 0.4.1: `dimension` (slowly changing dimensions, type 2), completing Phase 3. New in 0.5.0 (Phase 4): workflows with retries, parallel branches and notifications, `.hwf` import, `--env-file`, `${NAME:-default}`, `hoppin vars` and `hoppin run --json`. New in 0.5.1 (Phase 4.1): migration status per file in `hoppin hop analyze` (Ready / Ready with warnings / Partial / Planned / Unsupported) and Hop copy / move settings. New in 0.6.0 (Phase 5): SQL Server, Oracle, JSON, REST API input, Parquet, Amazon S3 and SFTP; PostgreSQL `COPY`, upsert / update / delete / insert-new by key, incremental reads with checkpoints, `hoppin db copy`; the web pipeline and workflow editor. New in 0.6.1 (Phase 5.1): incremental checkpoints that tell rows with the same time apart by key, `lookback` for late rows, every database output checked before the first commits; in the web GUI, run history kept in SQLite, schedules, cancel, saved connections, resuming a workflow. New in 0.6.2 (Phase 5.2): incremental text keys compared in binary order under any collation, a warning when no key is known, local state kept out of Git, opt-in tests on a real Snowflake account; in the web GUI, the outcome of each output, catch-up for missed schedules, run history export and `hoppin service` to start with the computer; for Hop migration, several files as one input, pipeline tests and more transforms. New in 0.6.3: pipeline tests compare by type (`typed` / `strict` / `compatible`, NULL apart from empty text, a fix for times that matched wrongly); 43 of 51 runnable Hop unit tests pass. New in 0.7.0 (Phase 7): rows passed between workflow actions (`to-result` / `from-result`), Hop's Formula, cross joins, `xml-output` from a template, checksum functions, `properties-input`, file contents in `file-list`, file names by regular expression; 35.0 % of the files in Hop 2.20's integration tests import (from 30.2 %) and 51 of 61 runnable Hop unit tests pass. New in 0.7.1: Formula precedence fixes, streaming joins of large key groups, stricter pipeline test files. New in 0.7.2: 58 of 61 runnable Hop unit tests pass (95 %). New in 0.7.3: Kafka, YAML input, `db-query` (SQL per row, row counts), median / percentile / standard deviation, `repeat`, `run-each` by groups and by file name, `${HOPPIN_DIR}`; 40.0 % of the Hop integration-test files import, 22.0 % without warnings. New in 0.8.0 (Phase 8): the Python package (`pip install hoppin`): run definitions, import Apache Hop files (`hoppin.import_hop(...).validate()` / `.run()`), read files into tables for pandas / Polars / Arrow, build pipelines step by step. New in 0.8.1: the web preview never runs steps that write to databases or call write APIs, integers with NULLs stay exact in pandas (`Int64`), Python round-trip tests per type and against MySQL / MariaDB / PostgreSQL, an install test after each PyPI release; 78 of 86 runnable Hop unit tests pass. New in 0.8.2: Python gets rows as Arrow record batches through the Arrow C stream interface (`iter_batches()`, `collect_arrow()`, `collect_polars()`, `arrow_stream()`), `collect()` of one million rows in about 0.8 s instead of 2.3 s, `to_pandas(dtype_backend="pyarrow")` without copies, tables shown in Jupyter, type hints. 0.8.3 fixes Arrow interchange with PyArrow 24 on macOS and checks installed wheels with and without PyArrow before PyPI publication.

Next: 0.9.0 Apache Hop compatibility (Phase 9) → 0.9.1 Pentaho `.ktr` / `.kjb` import (Phase 10) → 0.9.2 visual column mapping (Phase 11) → 0.9.3 step debugging and partial runs in the GUI (Phase 12) → 1.0.0 stability and production operations (Phase 13). 0.8.x patch releases keep improving accuracy, speed and memory use. The web GUI (Phase 6) keeps shipping in every release. The main tools Hoppin is compared with are Apache Hop, Pentaho Data Integration (Kettle), Talend Studio and KNIME.

In 0.8.5, the editor adds definition and output comparison, runtime profiles, multilingual palette search and select-column ordering. MCP adds definition diagnostics and reviewed loads; Git status, server metrics, readiness, request logs and scheduled-failure notifications are available. See [CHANGELOG](../../CHANGELOG.md) for limits and [coverage reports](../compatibility-reports.md) for the fixed-corpus measurement method.

0.8.8 added verified reject replay in the Web UI, recoverable MySQL writes, atomic lookback and historical reconciliation, streaming comparisons of sorted CSV keys, and a project-wide Hop import dry run. See [CHANGELOG](../../CHANGELOG.md#088---2026-12-21) for supported configurations and links to the guides.

0.8.10 restores most of the Apache Hop files that 0.8.9 stopped importing (typed Text File Input fields, output format masks and lengths, row numbers and limits, gzip input).

0.8.11 recovers the remaining files (1,090 of 2,521 integration-test files import, 43.2 %), adds multi-character separators, per-file row numbers, gzip output, common number masks and `hoppin verify-migration`, and checks 109 fixed Hop output cases.

0.8.12 widens Apache Hop import (Metadata Injection from Data Grid rows, Dimension Lookup without update, HTTP Post body parameters and more; 1,110 of 2,521 integration-test files import, 44.0 %), compares database and Excel outputs in `hoppin verify-migration` and runs it from the web UI, and ships faster released binaries (profile-guided optimization).

0.8.13 checks results against Apache Hop 2.20 running the same pipelines (53 saved outputs, now tests) and fixes the differences found in date comparison, NULL filtering, integer division, rounding and type changes; decimals beyond 28 digits are an error instead of being rounded. `cast`, integer CSV output and the `.xlsx` layout scan are faster.

0.8.14 adds monitoring and scheduling: `check-site`, `check-system` and `file-fresh` workflow actions, a time limit for `shell`, cron expressions and time windows for schedules, and an AI chat (Claude or OpenAI) in the web editor. Date masks, Formula comparisons and medians match Apache Hop, and 1,139 of 2,521 integration-test files import (45.2 %). Sorting and CSV, JSON, Parquet and XML output are faster.

0.8.15 adds users and roles for `hoppin serve`, a design check that warns about likely mistakes in pipelines and workflows, and a Library page with folders, tags and search. Imported Apache Hop pipelines keep number and date formats up to the outputs. XML, JSON Lines and SQLite reading is faster.

0.8.16 makes the web editor easier to use: a canvas with zoom, pan, multi-select and copy and paste, step settings named in the UI language, a file picker, saving an opened `.toml` file back to its folder, and a theme switch. Excel output keeps whole numbers longer than 15 digits, SQLite reads numbers with an exponent as numbers, and imported Hop workflows keep spaces in values.

0.8.17 prevents silent data accidents: a decimal result too small to store is an error instead of 0, rejected rows show up in Python results, `hoppin run --check --strict` fails on findings, and scheduled runs cut off by a stop or skipped are recorded. In the web UI, definitions can be saved under a name and run from the Library page, and the editor works on a phone. Apache Hop import covers the XML Output transform and manual JDBC URLs, and typed inputs convert and format values as Hop does. Database loads and JSON Lines and XML input are faster.

0.8.9 adds reviewed Hop migration policies, transactional checks for staged Snowflake loads, and comparisons of CSV output and saved execution reports. See the [release history](../../CHANGELOG.md#089---2026-12-22) and the [remaining migration work](hop-migration-open-work.ja.md) (Japanese).

## Priorities after v0.8.4

Prioritize Apache Hop migration and Snowflake integration. These milestones are proposed and supersede the version assignments and priorities of the earlier phase plan below. See the [Hop compatibility plan](hop-parity.md) and the [Snowflake migration guide](../hop-snowflake-migration-safety.ja.md) (Japanese).

- [ ] 0.8.5: Report Hop migration rates for all files and parsed files, classify warnings by impact, and establish fixed tests and dependency analysis. Prepare live Snowflake tests and Talend comparison jobs.
- [ ] 0.8.x: Import at least 1,135 of 2,521 parsed Hop files while retaining the existing 1,068. Test recovery and reruns for Snowflake period replacement and MERGE.
- [ ] 0.9.0: Import at least 1,261 files and reach 883 warning-free files out of all targets. Match at least 82 of the fixed 86 cases and retain all 73 selected cases. Add Snowflake filter and expression pushdown and execution plans.
- [ ] 0.9.1–0.9.2: Target 60% Hop imports. Investigate internal stage constraints, expand JOIN and incremental processing, and compare five workflows with Talend under the same conditions.
- [ ] 0.9.3–1.0: Complete regression tests, migration guidance, auditing, recovery and long-running tests. Verify correctness in all five workflows and reproduce at least 15% improvement over Talend in three or more on another day.

The Hop 2.20.0-rc1 figures are provisional user-provided results. The full set includes one unreadable file, for 2,522 total. Pin the file list and reconcile it with the existing 2,982-file corpus. Talend comparisons remain unmeasured until the environment is available. Continue regression testing existing Pentaho and GUI features.

## Released

### 0.0.2 — Fix the current implementation

- [x] Resolve the `--on-missing delete` conflict (separate the periods to delete from the periods that require input)
- [x] Define how multiple files for the same month are handled
- [x] Time-zone boundary tests
- [x] More tests for Japanese / Chinese identifiers
- [x] Regression tests for SQL generation
- [x] Clean up Cargo warnings

### 0.0.3 — Safety fixes

- [x] A file whose month can't be read is not treated as a missing month; stop if every input is unreadable
- [x] A run that would only delete data needs `--allow-delete-all`
- [x] The same file given twice is loaded once
- [x] Plan generation fails if the period column is not loaded
- [x] Unique run id per execution

### 0.1.0 — CSV and multilingual engine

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
- [x] Speed comparison with Apache Hop (Mac M4: 1M and 10M rows, see [benchmarks](../../benchmarks/README.md))
- [ ] `.hpl` / `.hwf` sample collection (moved to Phase 0)
- [x] Quoted fields with line breaks (RFC 4180); type inference never yields an unknown type (Hop pain point)
- [x] A file pattern that matches no file is an error by default; gzip input (Hop pain point)
- [x] Every reader (CSV, SQL files, later JSON / XML / HTTP) uses the same encoding setting; no platform-default encoding on any OS (Hop pain point)
- [x] Locale-independent parsing and output: UI language and OS locale never change number or date formats (Hop pain point)
- [x] Exact decimals (no floats, no scientific notation) (Hop pain point)
- [x] One null / empty-string rule, identical on every OS (Hop pain point)
- [x] Errors name the file, sheet, row and column (Hop pain point)
- [x] Golden-file regression tests for outputs and generated SQL (Hop pain point)
- [x] `hoppin doctor`: version, OS, available connectors (Hop pain point)

### 0.1.1 – 0.1.3 — Excel, period replace, databases

- [x] Excel reader on Calamine, streaming with bounded memory (xlsx / xlsm / xlsb / xls / ods)
- [x] Read Excel files Apache POI (and so Hop) can't ([Excel compatibility](../excel-compat.md)):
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
- [x] Load plans shared by every connector, per SQL dialect (`hoppin_core::sql`): period replace and append, stage checks, row count / total reconciliation, rollback, load history
- [x] Connections: `postgres://`, `mysql://`, `mariadb://` (TLS; MariaDB detected from the server version)
- [x] Destination: append and period replace (DELETE → INSERT in one transaction)
- [x] Source: table or query to any writer, exact decimals (`hoppin db export` to UTF-8 CSV)
- [x] CJK safety: UTF-8 / `utf8mb4` on the wire, MySQL strict mode (no silent truncation), `hoppin db check` (non-UTF-8 encodings, `utf8mb3` columns that cannot hold characters outside the BMP or emoji, collations that treat voiced and unvoiced kana as equal, non-InnoDB tables)
- [x] SQLite as a fourth backend (`sqlite:` URLs): local files, and the shared load scenarios run on every PR without a server
- [x] Tests against real PostgreSQL 17, MySQL 8.4 and MariaDB 11 in CI (service containers); the same 10 scenarios (replace, re-run, out-of-period abort, empty month abort, constraint and total-mismatch rollback, append, delete only, ...) on every backend
- [x] `hoppin db load` from CSV files (append and period replace), sharing the Snowflake command options incl. `--skip-unchanged` and webhooks, and Excel files
- [x] Snowflake authentication and connection (key pair, OAuth or password, from environment variables; [Snowflake](../snowflake.md))
- [x] Period replace into Snowflake (`hoppin replace --execute`; batch INSERT into a temporary table; [period replace](../period-replace.md))
- [x] Abort on failed checks, rollback, load history (file hash, run ID, `--skip-unchanged`)
- [x] Always quote identifiers and keep their case (CJK and lowercase names) (Hop pain point)
- [x] Close connections and roll back on every error path (Hop pain point)
- [x] Success / failure webhook notifications (Slack / Teams; [notifications](../notifications.md))
- [x] Preview web UI: `hoppin serve` (`start-hoppin.bat` on Windows) inspects a dropped CSV / TSV file; drag and drop, data preview, five UI languages
- [x] MCP server for AI clients (`hoppin mcp`): inspect, convert, dry runs; loads only with `--allow-execute`

### 0.3.0 — Hop analysis, pipeline definitions, graph engine

Phases 0, 1 and 2 (see above; open items stay there). Planned as 0.2.0 and 0.3.0, released together as 0.3.0.

- [x] `hoppin hop analyze` / `import` / `compare`
- [x] Pipeline definition files and `hoppin run` (CSV / Excel / database inputs and outputs, six transforms)
- [x] Graph engine: several inputs and outputs, branches, merges, filter and error routes, parallel steps, all-or-nothing outputs
