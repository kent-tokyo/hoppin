# Hoppin Roadmap

English | [Japanese](ROADMAP_ja.md)

**First goal: catch up with Apache Hop.** Hoppin is already ahead in file reading, CJK support and safe loads, but a general ETL tool also needs data transforms, multi-step pipelines and workflow management, which it lacks today. Development therefore moves to the ETL core: Hop file compatibility, a shared pipeline definition and a graph engine. The gap analysis, transform list and acceptance criteria are in [Apache Hop parity plan](docs/hop-parity.md).

Hoppin's goals, in three stages:

| Stage | Goal |
|---|---|
| 1 | Common jobs that run on Apache Hop today can be moved to Hoppin |
| 2 | Faster, lighter and easier to use than Apache Hop |
| 3 | Its own edge: CJK, Snowflake, Python and AI integration |

Parts of stages 2 and 3 are already done (fast CSV, CJK encodings, period replace, MCP). They are kept, but new work goes to stage 1 first.

Items marked “(Hop pain point)” come from recurring problems in Apache Hop's issue tracker; see [docs/hop-pain-points.md](docs/hop-pain-points.md).

## Status

Current version: 0.8.17 ([releases](https://github.com/kent-tokyo/hoppin/releases); crates.io: `hoppin`, `hoppin-core`, `hoppin-encoding`, `hoppin-csv`, `hoppin-excel`, `hoppin-db`, `hoppin-engine`, `hoppin-hop`, `hoppin-server`, `hoppin-snowflake`). Implemented: CSV reading in CJK encodings with detection, exact business number formats and type inference, Excel reading (including files Apache POI cannot read) and `.xlsx` writing, `hoppin inspect` / `convert` / `doctor` / `serve`, period replace from CSV or Excel into Snowflake (`hoppin replace --execute`) and PostgreSQL / MySQL / MariaDB / SQLite (`hoppin db load`) with load fingerprints for `--skip-unchanged`, webhook notifications, a preview web UI (file inspection, five UI languages), an MCP server for AI clients (`hoppin mcp`). New in 0.3.0: column mapping on load, European encodings and number / date formats, a change guard for period replace (`--max-change`), Apache Hop project analysis, import and output comparison (`hoppin hop analyze` / `import` / `compare`), pipeline definition files (`hoppin run`) and the graph engine (branches, merges, error routes, parallel steps). Phases 0–2 shipped together in 0.3.0 (published as 0.3.1, since 0.3.0 could not be published); there is no 0.2.0. New in 0.3.1: expressions with `calc`, `map` and `if-null` steps, `sort`, `group-by` and `unique` with spill to disk (Phase 3). New in 0.4.0 (Phase 3): `join`, `lookup`, `db-lookup`, `switch`, `append`, `validate`, `sequence`, `split`, `split-rows`, `pivot`, `unpivot`, `window` (lag / lead) and `diff`, each imported from its Apache Hop transform. New in 0.4.1: `dimension` (slowly changing dimensions, type 2), completing Phase 3. New in 0.5.0 (Phase 4): workflows with retries, parallel branches and notifications, `.hwf` import, `--env-file`, `${NAME:-default}`, `hoppin vars` and `hoppin run --json`. New in 0.5.1 (Phase 4.1): migration status per file in `hoppin hop analyze` (Ready / Ready with warnings / Partial / Planned / Unsupported) and Hop copy / move settings. New in 0.6.0 (Phase 5): SQL Server, Oracle, JSON, REST API input, Parquet, Amazon S3 and SFTP; PostgreSQL `COPY`, upsert / update / delete / insert-new by key, incremental reads with checkpoints, `hoppin db copy`; the web pipeline and workflow editor. New in 0.6.1 (Phase 5.1): incremental checkpoints that tell rows with the same time apart by key, `lookback` for late rows, every database output checked before the first commits; in the web GUI, run history kept in SQLite, schedules, cancel, saved connections, resuming a workflow. New in 0.6.2 (Phase 5.2): incremental text keys compared in binary order under any collation, a warning when no key is known, local state kept out of Git, opt-in tests on a real Snowflake account; in the web GUI, the outcome of each output, catch-up for missed schedules, run history export and `hoppin service` to start with the computer; for Hop migration, several files as one input, pipeline tests and more transforms. New in 0.6.3: pipeline tests compare by type (`typed` / `strict` / `compatible`, NULL apart from empty text, a fix for times that matched wrongly); 43 of 51 runnable Hop unit tests pass. New in 0.7.0 (Phase 7): rows passed between workflow actions (`to-result` / `from-result`), Hop's Formula, cross joins, `xml-output` from a template, checksum functions, `properties-input`, file contents in `file-list`, file names by regular expression; 35.0 % of the files in Hop 2.20's integration tests import (from 30.2 %) and 51 of 61 runnable Hop unit tests pass. New in 0.7.1: Formula precedence fixes, streaming joins of large key groups, stricter pipeline test files. New in 0.7.2: 58 of 61 runnable Hop unit tests pass (95 %). New in 0.7.3: Kafka, YAML input, `db-query` (SQL per row, row counts), median / percentile / standard deviation, `repeat`, `run-each` by groups and by file name, `${HOPPIN_DIR}`; 40.0 % of the Hop integration-test files import, 22.0 % without warnings. New in 0.8.0 (Phase 8): the Python package (`pip install hoppin`): run definitions, import Apache Hop files (`hoppin.import_hop(...).validate()` / `.run()`), read files into tables for pandas / Polars / Arrow, build pipelines step by step. New in 0.8.1: the web preview never runs steps that write to databases or call write APIs, integers with NULLs stay exact in pandas (`Int64`), Python round-trip tests per type and against MySQL / MariaDB / PostgreSQL, an install test after each PyPI release; 78 of 86 runnable Hop unit tests pass. New in 0.8.2: Python gets rows as Arrow record batches through the Arrow C stream interface (`iter_batches()`, `collect_arrow()`, `collect_polars()`, `arrow_stream()`), `collect()` of one million rows in about 0.8 s instead of 2.3 s, `to_pandas(dtype_backend="pyarrow")` without copies, tables shown in Jupyter, type hints. 0.8.3 fixes Arrow interchange with PyArrow 24 on macOS and checks installed wheels with and without PyArrow before PyPI publication.

Next: 0.9.0 Apache Hop compatibility (Phase 9) → 0.9.1 Pentaho `.ktr` / `.kjb` import (Phase 10) → 0.9.2 visual column mapping (Phase 11) → 0.9.3 step debugging and partial runs in the GUI (Phase 12) → 1.0.0 stability and production operations (Phase 13). 0.8.x patch releases keep improving accuracy, speed and memory use. The web GUI (Phase 6) keeps shipping in every release. The main tools Hoppin is compared with are Apache Hop, Pentaho Data Integration (Kettle), Talend Studio and KNIME.

In 0.8.5, the editor adds definition and output comparison, runtime profiles, multilingual palette search and select-column ordering. MCP adds definition diagnostics and reviewed loads; Git status, server metrics, readiness, request logs and scheduled-failure notifications are available. See [CHANGELOG](CHANGELOG.md) for limits and [coverage reports](docs/compatibility-reports.md) for the fixed-corpus measurement method.

0.8.8 added verified reject replay in the Web UI, recoverable MySQL writes, atomic lookback and historical reconciliation, streaming comparisons of sorted CSV keys, and a project-wide Hop import dry run. See [CHANGELOG](CHANGELOG.md#088---2026-12-21) for supported configurations and links to the guides.

0.8.10 restores most of the Apache Hop files that 0.8.9 stopped importing (typed Text File Input fields, output format masks and lengths, row numbers and limits, gzip input).

0.8.11 recovers the remaining files (1,090 of 2,521 integration-test files import, 43.2 %), adds multi-character separators, per-file row numbers, gzip output, common number masks and `hoppin verify-migration`, and checks 109 fixed Hop output cases.

0.8.12 widens Apache Hop import (Metadata Injection from Data Grid rows, Dimension Lookup without update, HTTP Post body parameters and more; 1,110 of 2,521 integration-test files import, 44.0 %), compares database and Excel outputs in `hoppin verify-migration` and runs it from the web UI, and ships faster released binaries (profile-guided optimization).

0.8.13 checks results against Apache Hop 2.20 running the same pipelines (53 saved outputs, now tests) and fixes the differences found in date comparison, NULL filtering, integer division, rounding and type changes; decimals beyond 28 digits are an error instead of being rounded. `cast`, integer CSV output and the `.xlsx` layout scan are faster.

0.8.14 adds monitoring and scheduling: `check-site`, `check-system` and `file-fresh` workflow actions, a time limit for `shell`, cron expressions and time windows for schedules, and an AI chat (Claude or OpenAI) in the web editor. Date masks, Formula comparisons and medians match Apache Hop, and 1,139 of 2,521 integration-test files import (45.2 %). Sorting and CSV, JSON, Parquet and XML output are faster.

0.8.15 adds users and roles for `hoppin serve`, a design check that warns about likely mistakes in pipelines and workflows, and a Library page with folders, tags and search. Imported Apache Hop pipelines keep number and date formats up to the outputs. XML, JSON Lines and SQLite reading is faster.

0.8.16 makes the web editor easier to use: a canvas with zoom, pan, multi-select and copy and paste, step settings named in the UI language, a file picker, saving an opened `.toml` file back to its folder, and a theme switch. Excel output keeps whole numbers longer than 15 digits, SQLite reads numbers with an exponent as numbers, and imported Hop workflows keep spaces in values.

0.8.17 prevents silent data accidents: a decimal result too small to store is an error instead of 0, rejected rows show up in Python results, `hoppin run --check --strict` fails on findings, and scheduled runs cut off by a stop or skipped are recorded. In the web UI, definitions can be saved under a name and run from the Library page, and the editor works on a phone. Apache Hop import covers the XML Output transform and manual JDBC URLs, and typed inputs convert and format values as Hop does. Database loads and JSON Lines and XML input are faster.

0.8.9 adds reviewed Hop migration policies, transactional checks for staged Snowflake loads, and comparisons of CSV output and saved execution reports. See the [release history](CHANGELOG.md#089---2026-12-22) and the [remaining migration work](docs/hop-migration-open-work.ja.md) (Japanese).

## Priorities after v0.8.4

Prioritize Apache Hop migration and Snowflake integration. These milestones are proposed and supersede the version assignments and priorities of the earlier phase plan below. See the [Hop compatibility plan](docs/hop-parity.md) and the [Snowflake migration guide](docs/hop-snowflake-migration-safety.ja.md) (Japanese).

- [ ] 0.8.5: Report Hop migration rates for all files and parsed files, classify warnings by impact, and establish fixed tests and dependency analysis. Prepare live Snowflake tests and Talend comparison jobs.
- [ ] 0.8.x: Import at least 1,135 of 2,521 parsed Hop files while retaining the existing 1,068. Test recovery and reruns for Snowflake period replacement and MERGE.
- [ ] 0.9.0: Import at least 1,261 files and reach 883 warning-free files out of all targets. Match at least 82 of the fixed 86 cases and retain all 73 selected cases. Add Snowflake filter and expression pushdown and execution plans.
- [ ] 0.9.1–0.9.2: Target 60% Hop imports. Investigate internal stage constraints, expand JOIN and incremental processing, and compare five workflows with Talend under the same conditions.
- [ ] 0.9.3–1.0: Complete regression tests, migration guidance, auditing, recovery and long-running tests. Verify correctness in all five workflows and reproduce at least 15% improvement over Talend in three or more on another day.

The Hop 2.20.0-rc1 figures are provisional user-provided results. The full set includes one unreadable file, for 2,522 total. Pin the file list and reconcile it with the existing 2,982-file corpus. Talend comparisons remain unmeasured until the environment is available. Continue regression testing existing Pentaho and GUI features.

## Plan

| Phase | Work | Release | Estimate |
|---|---|---|---|
| 0 | Apache Hop file analysis and comparison harness | 0.3.0 | 1–2 weeks |
| 1 | Shared pipeline definition, running `.hpl` | 0.3.0 | 2–3 weeks |
| 2 | Graph engine: branches, merges, error routes | 0.3.0 | 3–4 weeks |
| 3 | Joins, aggregation and the standard transforms | 0.4.0 | 4–6 weeks |
| 4 | Workflows, running `.hwf`, variables | 0.5.0 | 3–4 weeks |
| 4.1 | Migration accuracy: analysis status, file action settings, failure tests | 0.5.1 | 1 week |
| 5 | Databases, external connectors, incremental loads | 0.6.0 | 4–6 weeks |
| 5.1 | Reliability: incremental checkpoints, outputs checked before commit | 0.6.1 | done |
| 5.2 | Reliability finish: text key order, run outcome per output, missed schedules, Snowflake tests on a real account | 0.6.2 | done |
| 6 | Web GUI, pipeline tests, operations (in parallel; ships in each release) | 0.6.x → 0.7.0 | ongoing |
| 7 | Apache Hop compatibility: file import rate, output match, Hop's own tests | 0.7.0 | 3–4 weeks |
| 8 | Python binding; Arrow interchange, accuracy and speed | 0.8.0 → 0.8.x | done (0.8.3) |
| 9 | Apache Hop compatibility: import 50%, 100 output matches, child pipelines | 0.9.0 | 3–4 weeks |
| 10 | Pentaho `.ktr` / `.kjb` import (`hoppin kettle analyze` / `import`) | 0.9.1 | 2–3 weeks |
| 11 | Visual column mapping (like Talend tMap) | 0.9.2 | 3–4 weeks |
| 12 | Step debugging and partial runs in the GUI (like KNIME) | 0.9.3 | 2–3 weeks |
| 13 | Stability and production operations, distribution, migration case studies | 1.0.0 | 3–4 weeks |

Estimates assume one full-time developer reusing the existing code, and cover typical batch ETL jobs, not every Hop plugin. Snowflake bulk loading runs as a parallel track (below) and ships in whichever release it is ready for.

## Phase 0 — Apache Hop compatibility analysis (0.3.0)

- [x] Parse `.hpl` (transforms, hops, error handling, parameters)
- [x] Parse `.hwf` (actions, success / failure / unconditional hops)
- [x] Parse connections, variables, parameters and project dependencies (`project-config.json`, environment files, `metadata/rdbms`, nested projects)
- [x] Detect unsupported transforms and actions automatically (options: with `import`)
- [x] `hoppin hop analyze ./hop-project/`: compatibility report (pipelines, workflows, transforms used, transforms supported, support rate, pipelines that run unchanged, pipelines that need changes)
- [x] `hoppin hop import sales.hpl`: convert to the Hoppin pipeline definition
- [x] `hoppin hop compare sales.hpl`: run on Hop and Hoppin and compare outputs (text / Excel outputs; tables later)
- [ ] `.hpl` / `.hwf` samples from several Hop 2.x versions (Hop 2.20's own 2,982 files checked), including sub-pipeline parameter passing (Hop pain point)

## Phase 1 — Shared pipeline definition and `.hpl` execution (0.3.0)

One definition for everything: pipelines imported from Hop, built in the Web GUI, written by hand or created from Python all run on the same Rust engine.

- [x] Pipeline definition file (saved, versioned, reusable): TOML, [docs/pipelines.md](docs/pipelines.md)
- [x] Validation and execution plan (columns per step, unknown settings and columns with “did you mean”, cycles; `hoppin run --check`)
- [x] `hoppin run` for definition files and for imported `.hpl` (`hoppin hop import`)
- [x] First `.hpl` transforms: CSV / Excel input, text / Excel output, Select Values, Filter Rows, Add Constants, Dummy, table input / output
- [ ] Keep the fast CSV path: simple conversions must not slow down because the engine got more general

## Phase 2 — Graph engine (0.3.0)

- [x] Several inputs and outputs per pipeline (a directed acyclic graph of steps)
- [x] Steps run in parallel, connected by bounded queues (back pressure); a plain chain stays on one thread
- [x] Branch (copy and distribute), merge (append streams), conditional routes (filter true / false, Switch / Case)
- [x] Error routes per step (bad rows to a reject output instead of stopping the run)
- [x] Memory limit with spill to temporary disk for sorts, joins and aggregation
- [x] Deadlock-free lookups and joins by design (Hop pain point): both inputs are read as rows arrive

## Phase 3 — Standard transforms (0.4.0)

P0:

- [x] Columns: Select Values, Rename, Add Constants (`select`, `remove`, `rename`, `constant`, `cast`; column mapping and added columns also exist for loads)
- [x] Calculator, arithmetic, conditional expressions (`calc` step, [expressions](docs/pipelines.md#expressions))
- [x] Strings: trim, replace, substring, regular expressions
- [x] If Null, default values (`if-null`, `coalesce`)
- [x] Value Mapper, code conversion (`map`)
- [x] Dates: date arithmetic, year / month extraction, formatting
- [x] Filter Rows, Switch / Case (`filter`, `switch`; dropping total / subtotal / blank rows on load: done, `--skip-total-rows`, #56)
- [x] Append Streams, Union (`append`; merges for a union)
- [x] Sort Rows (`sort`)
- [x] Unique Rows (`unique`)
- [x] Group By: sum, count, average, min, max (`group-by`; also count distinct, first, last, concatenate)
- [x] Merge Join: inner, left, right, full (`join`)
- [x] Stream Lookup (`lookup`)
- [x] Database Lookup (`db-lookup`)
- [x] Data Validator: required, range, format (`validate`)

P1:

- [x] Add Sequence, row numbers (`sequence`)
- [x] Pivot, Unpivot (`pivot`, `unpivot`; month columns to rows on load: `--unpivot`, #56)
- [x] Split a column, split into several rows (`split`, `split-rows`)
- [x] Lag, Lead (`window`)
- [x] Merge Rows (diff), change detection (`diff`; a change guard for period replace: `--max-change`, #53)

P2:

- [x] SCD Type 2 (`dimension`)

## Phase 4 — Workflows and `.hwf` (0.5.0)

- [x] Workflow engine separate from the pipeline engine, like Hop's pipeline / workflow split
- [x] Success / failure / unconditional hops
- [x] Actions: file exists, move / copy files, run SQL, run pipeline, run child workflow, notify (webhook)
- [x] Parameters passed to child pipelines and workflows
- [x] Retry, parallel branches and waiting for them to finish
- [x] Run imported `.hwf`
- [x] One documented variable precedence (CLI > env var > environment file > default; a project level comes with projects) and `${VAR:-default}`; undefined variables are errors (Hop pain point)
- [x] `hoppin vars`: show every resolved value and its source, secrets masked (Hop pain point)
- [x] Exit codes for success / partial failure / failure; no silent failures (Hop pain point)
- [x] JSON output of run results

## Phase 4.1 — Migration accuracy (0.5.1)

- [x] `hoppin hop analyze` shows what runs with the current version (Ready / Ready with warnings / Partial / Planned / Unsupported, from a trial import) apart from planned coverage
- [x] Copy / Move files settings: several source folders, subfolders, destination file, what to do when the target exists
- [x] Tests: workflow failure exit codes, retries that load once, a failing parallel branch
- [ ] Migration tests with Hop projects from outside this repository

## Phase 5 — Connectors and incremental loads (0.6.0)

Order of work: MySQL bulk load, PostgreSQL `COPY`, upsert / merge, incremental sync with checkpoints, database-to-database transfer, JSON / JSON Lines, REST API, then Oracle, SQL Server, SFTP / S3 / Parquet. Snowflake PUT + COPY runs in parallel (tested against mocks). Shared load tests: 1M and 10M rows, Japanese table and Chinese column names, DECIMAL precision, duplicate keys, a period replace that stops halfway, rerunning an incremental load, peak memory.

| Connector / format | Priority |
|---|---|
| Snowflake PUT + COPY INTO | P0 (parallel track; done in 0.6.0: `COPY INTO` through an external stage on S3) |
| PostgreSQL `COPY` | P0 (done: `db-output`) |
| MySQL bulk load | P0 (done: rows go straight into the table in one transaction; `LOAD DATA LOCAL INFILE` later, the driver does not support it yet) |
| Database-to-database transfer | P0 (done: `hoppin db copy`) |
| JSON, JSON Lines | P0 (done: `json-input`, `json-output`) |
| REST API | P0 (done: `rest-input`, JSON APIs with cursor, page-number and `Link` header paging) |
| SQL Server | P1 (done: every database feature, `sqlserver://`; Hop MSSQL connections imported) |
| Oracle | P1 (done: every database feature, `oracle://` by service name, no Oracle Client needed; Hop Oracle connections imported) |
| Amazon S3 | P1 (done: `s3://` in every file step; AWS environment credentials, S3-compatible endpoints) |
| SFTP | P1 (done: `sftp://` in every file step; known_hosts check, password or key sign-in) |
| Parquet | P1 (done: `parquet-input`, `parquet-output`; Hop Parquet output imported) |
| XML | P1 |
| Google Sheets, BigQuery, Azure Blob Storage | P2 |
| Kafka | P3 |

- [x] Bulk loads: `db-output` uses `COPY` on PostgreSQL and loads straight into the table inside the transaction (no stage table) when adding rows; 1M rows: PostgreSQL 4.5 s → 2.8 s, MySQL 8.4 s → 6.3 s. Apache Hop's PostgreSQL and MySQL bulk loaders are imported as `db-output`
- [x] Upsert, update and delete by key (`db-output` `mode`; Hop Insert / update, Update, Delete imported)
- [ ] Load strategies: Append, Replace, Period Replace (done), Upsert (done), Merge (synchronize after merge)
- [x] Incremental sync from databases: `db-input` `incremental` with checkpoints saved after a successful run, `hoppin run --full`
- [x] Database-to-database copy: `hoppin db copy` with `--create` (types mapped per database), upsert and incremental
- [ ] Incremental sync of files (only new or changed files)
- [ ] Schema evolution (new columns, type changes) with a confirmation step

### Additional database destinations

SQL Server and Oracle are implemented. After Snowflake bulk loading is verified in a live environment, consider Databricks followed by BigQuery; start with Databricks when recurring input files and a workspace for integration testing are available.

- [ ] Databricks: load Excel and CSV through a Unity Catalog volume, validate in staging, and replace the selected month in an existing Delta table with `REPLACE WHERE` through a SQL warehouse.
- [ ] BigQuery: batch-load into staging, reconcile row counts and configured totals, and replace the selected month with a transactional `DELETE` and `INSERT`.
- [ ] Before releasing each connector, test CJK identifiers and values, validation failures, empty input, preservation of other months, and duplicate-free reruns in a live environment.

Consider Microsoft Fabric Warehouse and Amazon Redshift when a concrete ingestion workflow and staging location are available for testing. Verify Azure SQL Database authentication and bulk loading before listing it as supported.

## Phase 5.1 — Reliability (0.6.1)

- [x] Incremental checkpoints with the time and the key of the last row (`incremental-key`, default the primary key), `lookback`, `incremental-nulls`
- [x] Every database output loads and checks its rows before the first commits; a damaged state file stops the run

## Phase 5.2 — Reliability finish (0.6.2)

- [x] Local state (`.hoppin/` run history, test results) kept out of Git, checked in CI
- [x] Text keys compared in binary order on both sides, whatever the column's collation (case, accents, width, kana, CJK, composite keys); warning when no key is known
- [x] Run outcome per output in the GUI: all written, rolled back, partly written (rerun needed), cancelled
- [x] Schedules missed while `hoppin serve` was stopped: run once on start; run history export
- [x] Opt-in tests on a real Snowflake account (never in normal CI)

## Phase 6 — Web GUI, tests and operations (0.6.x → 0.7.0)

The GUI is built step by step from Phase 1 and completed here. Goal: easier to use than Hop's GUI. Work on it starts now, in parallel with Phase 5.

A preview exists (`hoppin serve`: drag and drop, data preview, five languages).

- [ ] Canvas: build pipelines and workflows by drag and drop
- [ ] Step search in Japanese, English and Chinese
- [ ] Data preview at any step; preview row limit pushed to the source (Hop pain point)
- [ ] Column mapping: automatic with manual fixes
- [ ] Run monitor: rows, speed and errors per step
- [ ] Debugging: show where an error happened and the rows involved
- [ ] Undo / redo
- [ ] Diff of definitions and outputs before and after a change
- [ ] Environments: development, staging, production
- [ ] Pipeline unit tests: input data and expected results at any step (Hop has this)
- [ ] Open and edit `.hpl` / `.hwf`
- [ ] Japanese, English, Simplified Chinese, Traditional Chinese, Korean
- [ ] Long tasks (preview, file listing, git status) run in the background with progress and cancel; validation errors shown inline (Hop pain point)
- [ ] Existing screens kept: mojibake detection, Snowflake settings, replace confirmation, run history
- [ ] Graceful shutdown on SIGTERM, health and readiness endpoints; structured JSON logs, OpenTelemetry (Hop pain point)

## Phase 7 — Apache Hop compatibility (0.7.0)

Measured on Apache Hop 2.20's own integration tests ([compatibility report](docs/hop-compat-report.md)), published with every release.

- [x] Pipeline tests and Hop's unit tests (`hoppin test`, Run pipeline unit tests), XML input, Pipeline / Workflow executor, JavaScript to `calc`, Synchronize after merge
- [x] Partial files (846 at 0.6.1, 718 at 0.7.0) broken down by cause, fixed from the largest
- [x] More transforms (Hop's frequent ones first), XML output
- [ ] Metadata injection: an alternative (templates with parameters)
- [ ] Output match with Hop: Hop's own unit tests on imported pipelines, `hoppin hop compare`
- [ ] Hop projects from outside this repository (goal: 100)

| Indicator | 0.6.1 | 0.7.0 goal | 0.7.0 result | 0.7.3 result | 1.0.0 |
|---|---:|---:|---:|---:|---:|
| Transform uses with an equivalent | 73.4% | 80% | 78.8% | 80.6% | 90% |
| Action uses with an equivalent | 82.1% | 90% | 90.8% | 91.3% | 95% |
| Transform uses, excluding not-planned plugins | 85.7% | 92% | 92.0% | 93.8% | 97% |
| Files that import without warnings | not measured | — | 13.8% | 22.0% (goal 20%) | — |
| Files that import (with warnings) | 17.4% | 35% | 35.0% | 40.0% (goal 40%) | 60% |
| External projects migrated | not measured | 70% | not measured | not measured | 90% |
| Output match for supported features (Hop unit tests that pass) | not measured | 99.9% | 84% (51 of 61) | 77% (67 of 86) | 100% |

## Phase 8 — Python binding (0.8.0)

- [x] PyO3 + maturin, `pip install hoppin` (PyPI Trusted Publishing is registered)
- [x] Run pipelines and workflows from Python; read Excel / CSV with Hoppin's readers
- [x] Build pipelines in Python (`hoppin.read_excel(...).filter(...).group_by(...)`), upsert into databases
- [x] Polars / Arrow and pandas interchange; Jupyter (0.8.2: Arrow C stream, `iter_batches()`, `collect_arrow()` / `collect_polars()`, no temporary files)
- [x] Exact integers with NULLs in pandas, type round-trip tests, database tests from Python, install test after PyPI (0.8.1)
- [x] Web preview never writes to databases (0.8.1)

## Phase 9 — Apache Hop compatibility (0.9.0)

- [ ] Files that import: 40% → 50%; without warnings: 22% → 35%
- [ ] Output match: 100 or more Hop unit tests that pass (78 at 0.8.1)
- [ ] Workflows that are partial only because of their child pipelines; dependencies between parent and child files
- [ ] Mask Fields, Enhanced JSON Output, SFTP put / get actions
- [ ] Python: diagnose many Hop files at once (`hoppin.import_hop` over a folder)

### Notes and comments

- [ ] Import Hop notes with their text, position, size, and display settings; preserve settings Hoppin cannot display and report them during migration. Notes do not affect execution.
- [ ] In the pipeline and workflow editor, create, display, and edit notes and add descriptions to transforms, actions, and their settings. Provide a searchable note list that navigates to the selected note.
- [ ] Test note import and save with Hop `.hpl` / `.hwf` files, including Japanese text, line breaks, multiple notes, and layout and display settings. If Hop-format export is added, verify the saved files in Hop too.
- [ ] Define how hand-written XML comments are handled when editing and saving Hop files. Preserve them where supported; warn before saving if they would be lost.

## Phase 10 — Pentaho Data Integration import (0.9.1)

Pentaho Data Integration (Kettle) is where Apache Hop came from, so its `.ktr` (transformation) and `.kjb` (job) files reuse most of the Hop importer.

- [ ] `hoppin kettle analyze` / `hoppin kettle import`: same status report and TOML output as `hoppin hop`
- [ ] Kettle names of steps and job entries mapped to their Hop equivalents; Kettle-only steps listed
- [ ] Repository connections and shared objects (`shared.xml`) turned into parameters, passwords never written

## Phase 11 — Visual column mapping (0.9.2)

A mapping editor like Talend's tMap in the web GUI.

- [ ] Input columns, expressions, output columns and output types side by side; drag and drop
- [ ] Type conversion, lookups and joins, NULL handling and conditions in the same editor
- [ ] Live preview of the mapped rows

## Phase 12 — Step debugging and partial runs (0.9.3)

- [ ] Run a pipeline up to a chosen step and look at the rows of any step (like KNIME)
- [ ] Re-run from a step with the cached rows of the steps before it
- [ ] Breakpoints on row conditions

## Phase 13 — Stability and production operations (1.0.0)

- Prometheus run metrics are available at `GET /metrics`; see [monitoring](docs/monitoring.md). Audit logs and schedule-failure notifications remain planned.

A [local Docker build](packaging/container/README.md) is available. CI runs the non-root image, checks the embedded Web UI and scans for fixed critical vulnerabilities. Publishing an official registry image remains open.

- [ ] Official Docker image (minimal, non-root, scanned in CI; Hop pain point)
- [ ] Windows service, systemd and launchd setups for `hoppin serve`
- [ ] Audit log, Prometheus metrics, failure notifications for scheduled runs
- [ ] Git support for pipelines and workflows
- [ ] Low memory use on large data, database lookup cache, batched SQL, Kafka offsets
- [ ] Benchmarks against Apache Hop, Pentaho, Polars and DuckDB published on the same machine; migration case studies
- [ ] Measure the parity criteria below
- [ ] Behaviour changes only in minor releases, always in the CHANGELOG (Hop pain point)

## Parallel track — Snowflake bulk load and safety

Not blocked by the phases above.

- [ ] Secrets from environment variables, key-pair file or OS keychain; never written to files, history or logs (Hop pain point; environment variables and key-pair file done, OS keychain later)
- [x] Compress and upload to a stage, `COPY INTO`; remove stage files on success, keep them on failure (Hop pain point; done in 0.6.0 with `--stage` through an external stage on S3; internal stages with `PUT` are not possible with the current driver)
- [ ] Round-trip tests for `DATE`, `TIMESTAMP_NTZ / LTZ / TZ`, `BOOLEAN` and null (Hop pain point)

## Parallel track — AI integration through MCP

1. [x] **Step preview without writing to pipeline destinations.** `pipeline_preview` reuses the Web editor's preview to return column types, row counts and up to 100 sample rows per route. It keeps local file inputs within the configured roots and blocks steps that access external services or write outside the preview.
2. [x] **Definition authoring and structured diagnostics.** Expose the step catalog and settings, validate proposed definitions before saving, and return step-level errors, warnings and rejected row counts as structured data.
3. [x] **Execution tied to a reviewed plan and run history.** Bind approval to the specific input, destination and affected period before running a load. Return a run ID for progress, failures and rejected row counts.

## Deferred

Lower priority until stage 1 is reached:

- AI-generated pipelines
- Distributed execution, Spark / Flink integration
- Real-time streaming
- An advanced built-in scheduler (scheduled runs use cron / Task Scheduler and workflows)
- Full compatibility with Java plugins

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
- [x] Speed comparison with Apache Hop (Mac M4: 1M and 10M rows, see [benchmarks](benchmarks/README.md))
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
- [x] Load plans shared by every connector, per SQL dialect (`hoppin_core::sql`): period replace and append, stage checks, row count / total reconciliation, rollback, load history
- [x] Connections: `postgres://`, `mysql://`, `mariadb://` (TLS; MariaDB detected from the server version)
- [x] Destination: append and period replace (DELETE → INSERT in one transaction)
- [x] Source: table or query to any writer, exact decimals (`hoppin db export` to UTF-8 CSV)
- [x] CJK safety: UTF-8 / `utf8mb4` on the wire, MySQL strict mode (no silent truncation), `hoppin db check` (non-UTF-8 encodings, `utf8mb3` columns that cannot hold characters outside the BMP or emoji, collations that treat voiced and unvoiced kana as equal, non-InnoDB tables)
- [x] SQLite as a fourth backend (`sqlite:` URLs): local files, and the shared load scenarios run on every PR without a server
- [x] Tests against real PostgreSQL 17, MySQL 8.4 and MariaDB 11 in CI (service containers); the same 10 scenarios (replace, re-run, out-of-period abort, empty month abort, constraint and total-mismatch rollback, append, delete only, ...) on every backend
- [x] `hoppin db load` from CSV files (append and period replace), sharing the Snowflake command options incl. `--skip-unchanged` and webhooks, and Excel files
- [x] Snowflake authentication and connection (key pair, OAuth or password, from environment variables; [Snowflake](docs/snowflake.md))
- [x] Period replace into Snowflake (`hoppin replace --execute`; batch INSERT into a temporary table; [period replace](docs/period-replace.md))
- [x] Abort on failed checks, rollback, load history (file hash, run ID, `--skip-unchanged`)
- [x] Always quote identifiers and keep their case (CJK and lowercase names) (Hop pain point)
- [x] Close connections and roll back on every error path (Hop pain point)
- [x] Success / failure webhook notifications (Slack / Teams; [notifications](docs/notifications.md))
- [x] Preview web UI: `hoppin serve` (`start-hoppin.bat` on Windows) inspects a dropped CSV / TSV file; drag and drop, data preview, five UI languages
- [x] MCP server for AI clients (`hoppin mcp`): inspect, convert, dry runs; loads only with `--allow-execute`

### 0.3.0 — Hop analysis, pipeline definitions, graph engine

Phases 0, 1 and 2 (see above; open items stay there). Planned as 0.2.0 and 0.3.0, released together as 0.3.0.

- [x] `hoppin hop analyze` / `import` / `compare`
- [x] Pipeline definition files and `hoppin run` (CSV / Excel / database inputs and outputs, six transforms)
- [x] Graph engine: several inputs and outputs, branches, merges, filter and error routes, parallel steps, all-or-nothing outputs

## Parity criteria

Feature counts alone do not show whether Hoppin can replace Hop in real work. These targets decide it (not measured yet):

| Criterion | First target | Final target |
|---|---|---|
| Representative Hop jobs that run unchanged | 80% | ≥ 95% |
| Result match for features declared supported | 100% | 100% |
| Required business jobs migrated successfully | 100% | 100% |
| Lost CJK characters | 0 | 0 |
| Unintended duplicates on re-run | 0 | 0 |

## Benchmark targets

Targets, not measurements. Tracked continuously from early development; baseline machine: Mac M4 / 16 GB.

| Metric | Target |
|---|---|
| CLI startup | ≤ 100 ms |
| Server startup | ≤ 1 s |
| Idle server memory | ≤ 80 MB |
| CSV, 1M rows | ≥ 2× Apache Hop |
| CSV, 10M rows | ≥ 3× Apache Hop (final: 5×) |
| Excel, 100k rows | ≥ 1.5× Apache Hop (final: 3×) |
| Peak memory | ≤ 50% of Apache Hop (final: 25%) |
| Joins and aggregation | Same as Apache Hop (final: 2×) |
| GUI startup | ≤ 2 s (final: 1 s) |
| Memory for a simple 10 GB CSV conversion | ≤ 512 MB |
| CJK correctness: value match (ja / zh / ko) | 100% |
| CJK correctness: mojibake or dropped characters | 0 |
| Row-count match after Snowflake load | 100% |
| Unintended duplicates on re-run | 0 |

For Snowflake, measure local conversion, transfer and Snowflake-side processing time separately.

First measurement (2026-12-16, Hoppin 0.1.0 vs Hop 2.20, `benchmarks/README.md`): CSV 1M rows 2.6–3.6× (met), CSV 10M rows 1.0–1.8× (**not met**; needs a faster read path and parallel decode), peak memory under 2 % of Hop (met).

Second measurement (2026-12-16, after the three-thread read path, #39 / #40; Mac M4): CSV 10M rows 4.0–5.8× read and 5.0–5.3× convert (met), about 9 MiB peak memory, converted files byte-identical.

Third measurement (2026-12-23, Hoppin 0.8.11 vs Hop 2.20 running the same `.hpl` files, cloud VM): Excel 100k rows 21.8× (final target met), lookup 1.8–3.7× and group-by 3.6–9.7× (met), CSV conversion as an imported pipeline 3.8× at 1M rows (met) and 1.7× at 10M (**not met**), peak memory 2–28 % of Hop (met). CLI start-up 2.9 ms, server start-up 7 ms, idle server 21 MiB, 10 GB CSV conversion in 14 MiB (all met).
