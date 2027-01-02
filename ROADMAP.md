# Hoppin Roadmap

English | [Japanese](ROADMAP_ja.md)

**First goal: catch up with Apache Hop.** Hoppin is already ahead in file reading, CJK support and safe loads, but a general ETL tool also needs data transforms, multi-step pipelines and workflow management, which it lacks today. Development therefore moves to the ETL core: Hop file compatibility, a shared pipeline definition and a graph engine. The gap analysis, transform list and acceptance criteria are in [Apache Hop parity plan](docs/archive/hop-parity.md).

Hoppin's goals, in three stages:

| Stage | Goal |
|---|---|
| 1 | Common jobs that run on Apache Hop today can be moved to Hoppin |
| 2 | Faster, lighter and easier to use than Apache Hop |
| 3 | Its own edge: CJK, Snowflake, Python and AI integration |

Parts of stages 2 and 3 are already done (fast CSV, CJK encodings, period replace, MCP). They are kept, but new work goes to stage 1 first.

Items marked “(Hop pain point)” come from recurring problems in Apache Hop's issue tracker; see [docs/hop-pain-points.md](docs/hop-pain-points.md).

## Generic ETL reliability track

Hoppin is industry-neutral. Domain-specific libraries and UI steps, including
`hoppin-chematic`, are outside the core roadmap. Business rules run in user
pipelines or through the generic extension contract. Apache Hop migration stays
the first goal; Reliability receives particular attention alongside Performance,
Compatibility, Usability and Extensibility.

This R1–R10 track is separate from the existing Hop phase numbers. See
[implemented settings, limits and runnable examples](docs/generic-reliability.md).
The accepted R1–R10 follow-ups now have local acceptance coverage within the
limits below. Live Snowflake verification remains deferred by user request;
this does not replace the separate Apache Hop migration roadmap.

| Order | Theme | Implementation | Acceptance and limits |
|---|---|---|---|
| R1 | Advanced Lookup | Eight match modes, metadata, unmatched policies | Measured: [1M-row release baseline](benchmarks/reliability-lookup-2026-12-27.md), 100k keys, 3 repetitions; all 27M output rows verified |
| R2 | Temporal processing | Stream temporal/as-of lookup, half-open intervals, overlap validation | Implemented: nanosecond/date/UTC-offset corpus and CSV, SQLite, both Excel epochs and pinned-reference parity |
| R3 | Data quality | Cross-column expressions, referential checks, dataset gates and persistent reviewed resume | Implemented; restart, concurrency, input-change and browser checks cover reviewed resume |
| R4 | Schema drift | Name-based runtime contracts; immutable input snapshots with explicit revision updates; CSV/Excel drift UI, confirmed sheet/header suggestions, embedded pipeline enforcement | Implemented; candidates cover the bounded preview grid and require confirmation |
| R5 | Profiling | Bounded first/reservoir sampling, reproducible seed, numeric statistics/histograms and top-value distributions; configurable five-language CSV/Excel analysis | Implemented; sample scope, memory limitations and approximate display statistics are explicit |
| R6 | Reconciliation | Aggregate adjustments with reasons and expected/excluded reports; opt-in staged DB totals; before-COMMIT target checks for full/scoped replacement | Local acceptance implemented; live Snowflake acceptance deferred by user request |
| R7 | Matching | Exact blocked fuzzy indices with compact duplicate counts, optional normalization, and spillable connected-component candidate clusters | Implemented; explicit per-block work/memory bounds and preview scope |
| R8 | Traceability | Column dependencies, immutable reference catalog, typed pinned snapshots and scoped runtime provenance | Implemented; full-read/checksum flags, bounded metadata and old-version retention are explicit |
| R9 | Extensions | Typed REST/process/Python batches and checksum-pinned, import-free embedded WASM with fuel/memory/deadline limits | Implemented: persistent native C ABI worker, pinned identity, owned-buffer release and pre-commit shutdown; native code remains trusted |
| R10 | Advanced transforms | Validated lazy ancestor expansion with cardinality limits; dimensioned unit catalog, exact rational arithmetic and explicit output rounding | Implemented; forest/index memory remains bounded and in-memory; recursive workflow execution is outside this step |

## Status

Current version: 0.8.45 ([releases](https://github.com/kent-tokyo/hoppin/releases), crates.io and PyPI: `hoppin`). Hoppin reads CSV (CJK encodings), Excel, JSON, XML, Parquet, databases and REST APIs; runs pipelines and workflows with a graph engine; reloads chosen periods safely into Snowflake and databases; imports Apache Hop (and, for a limited set of steps, Pentaho) files; and offers a web editor with users and roles, schedules, a Python package and an MCP server. See the [README](README.md) and the [documentation index](docs/README.md).

Next: 0.9.0 Apache Hop compatibility (Phase 9) → 0.9.1 Pentaho `.ktr` / `.kjb` import (Phase 10) → 0.9.2 visual column mapping (Phase 11) → 0.9.3 step debugging and partial runs in the GUI (Phase 12) → 1.0.0 stability and production operations (Phase 13). 0.8.x patch releases keep improving accuracy, speed and memory use. The web GUI (Phase 6) keeps shipping in every release. The main tools Hoppin is compared with are Apache Hop, Pentaho Data Integration (Kettle), Talend Studio and KNIME.

What each release changed is in the [CHANGELOG](CHANGELOG.md).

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

- [x] Canvas: build pipelines and workflows by drag and drop
- [x] Step search in Japanese, English and Chinese
- [x] Data preview at any step; preview row limit pushed to the source (Hop pain point)
- [ ] Column mapping: automatic with manual fixes
- [x] Run monitor: rows, speed and errors per step
- [ ] Debugging: show where an error happened and the rows involved
- [x] Undo / redo
- [ ] Diff of definitions and outputs before and after a change
- [ ] Environments: development, staging, production
- [x] Pipeline unit tests: input data and expected results at any step (Hop has this)
- [ ] Open and edit `.hpl` / `.hwf`
- [x] Japanese, English, Simplified Chinese, Traditional Chinese, Korean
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

### Proposed criteria for 1.0.0

A proposal from the 0.8.39 review. It is not decided yet.

| Criterion | Proposed bar | At 0.8.39 |
|---|---|---|
| Public Hop files that import | 85 % or more | 55.2 % (1,022 of 1,850, [report](docs/hop-compat-report.md)) |
| Public Hop projects that import completely | 60 % or more | 20 of 94 (21 %) |
| Pipelines compared with Apache Hop | 10,000 or more | 4,080 |
| 38-digit decimals | the same in the main functions | arithmetic, `sum`, `avg` and `sql` keep 38; `round`, `floor`, `ceil`, `abs` and `to_number` keep 38 from 0.8.40 |
| MySQL and PostgreSQL | tests against real servers keep passing | in the [database workflow](.github/workflows/db.yml) |
| Snowflake | not required for 1.0; its verification status is published separately ([connectors](docs/connectors.md)) | mocks only; no real connection is made |
| Long run | 72 hours | **Undecided.** Not started; to be agreed before 1.0 |
| Compatibility of APIs and file formats | a written policy | written: [compatibility and upgrades](docs/compatibility.md) |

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

Fourth measurement (2026-12-26, Hoppin 0.8.18 before release vs Hop 2.20, cloud VM): Excel 100k rows 27.0×, lookup 5.5–11.6× and group-by 4.0–9.9× (final 2× met), imported CSV conversion 18.0× at 1M and 8.5× at 10M (final 5× met). With 0.8.17 the same day, 10 GB CSV conversion took 13 MiB.
