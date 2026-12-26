# Hoppin

[![Latest release](https://img.shields.io/github/v/release/kent-tokyo/hoppin?label=release)](https://github.com/kent-tokyo/hoppin/releases/latest)
[![crates.io version](https://img.shields.io/crates/v/hoppin)](https://crates.io/crates/hoppin)
[![PyPI version](https://img.shields.io/pypi/v/hoppin)](https://pypi.org/project/hoppin/)
[![CI](https://github.com/kent-tokyo/hoppin/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/kent-tokyo/hoppin/actions/workflows/ci.yml)
[![codecov](https://codecov.io/gh/kent-tokyo/hoppin/graph/badge.svg)](https://codecov.io/gh/kent-tokyo/hoppin)
[![Ask DeepWiki](docs/assets/ask-deepwiki.svg)](https://deepwiki.com/kent-tokyo/hoppin)

English | [Japanese](README_ja.md) | [Simplified Chinese](README_zh-Hans.md)

**Lightweight, fast ETL in a single binary.** Hoppin is an ETL tool written in Rust and a migration target for Apache Hop: it loads CSV, Excel, JSON, Parquet, databases and REST APIs into Snowflake, PostgreSQL, MySQL, SQL Server, Oracle and more, runs pipelines and workflows imported from Hop, and reloads a chosen period of data safely. It reads business files in any encoding, with first-class support for Chinese, Japanese and Korean data.

![The Hoppin pipeline editor after a run: a sales CSV file is filtered, totaled by branch and written to CSV files, with the row count under each step and a preview of the totals](docs/images/pipeline-editor.en.png)

> Hoppin is in development (0.x; the current release is 0.8.17). Everything below works today unless it is marked as a preview; see [ROADMAP.md](ROADMAP.md) for what comes next and [CHANGELOG.md](CHANGELOG.md) for what changed in each release.

## Why Hoppin

- **Light and fast**: one binary, no JVM; in our [benchmark](benchmarks/README.md) six Apache Hop pipelines, imported unedited, run 3.6–22× faster than in Hop at 1 million rows (Excel: 100,000) and 1.7–3.6× faster at 10 million, and a 10 GB CSV file converts in 42 seconds with 14 MiB of memory.
- **A migration target for Apache Hop**: `hoppin hop analyze` reports what a Hop project needs to move, `hoppin hop import` turns `.hpl` / `.hwf` files into Hoppin pipelines and workflows, and `hoppin hop compare` checks the outputs match.
- **Files to databases and warehouses**: CSV, Excel (including files Apache POI cannot open), JSON, Parquet, REST APIs, S3 and SFTP into Snowflake, PostgreSQL, MySQL / MariaDB, SQL Server, Oracle and SQLite, with bulk loads, upsert and incremental reads.
- **Safe reloads**: replace only the chosen months (or days) in one transaction, after checking the new data, with a load history and webhook notifications.
- **Pipelines, workflows and a web editor**: joins, lookups, aggregates, pivots, slowly changing dimensions, retries and schedules, in a TOML file or on a visual canvas.

## Multilingual and CJK data

- **Legacy encodings, detected and converted**: Shift_JIS / CP932, EUC-JP, GBK / GB18030, Big5, EUC-KR / CP949, European code pages (Windows-1250 for Hungarian / Polish / Czech, Windows-1252 / Latin-1, ISO-8859-2, Cyrillic, Greek, Turkish, Baltic), UTF-16 and UTF-8 with or without BOM, read as a stream in constant memory (0.1.0).
- **No mojibake, no silent data loss**: invalid bytes and characters the target encoding cannot hold are reported with their line, never dropped or replaced with `?`; values that look like mojibake (text decoded with the wrong encoding) are flagged (0.1.0).
- **CJK identifiers in Snowflake**: Japanese / Chinese / Korean table and column names are quoted and kept as-is (`hoppin replace --execute`).
- **Full-width / half-width normalization**: optional conversion of full-width letters and digits to ASCII and of half-width katakana to full-width; the CP932 "wave dash" problem (U+301C vs U+FF5E) handled on output (0.1.0).
- **Japanese era dates**: Reiwa-era dates, written out in full or abbreviated as `R8.11.4`, are recognized as dates (0.1.0).
- **UI in Japanese, English, Simplified Chinese, Traditional Chinese and Korean** (web UI preview).

## Start the Web UI on Windows

1. Download `hoppin-<version>-windows-x64.zip` from the [latest release](https://github.com/kent-tokyo/hoppin/releases/latest).
2. Extract the ZIP and double-click `start-hoppin.bat` next to `hoppin.exe`. Your default browser opens at `http://localhost:4580/`. The ZIP includes the executable and Web UI.
3. Close the console window to stop Hoppin. Run `start-hoppin.bat 4581` from a terminal to use port 4581.

For Docker, see the [container guide](packaging/container/README.md). For database load recovery and rejected rows, see [recoverable runs](docs/recoverable-runs.md).

## Quick start: CSV files (0.1.0)

```sh
cargo install hoppin

# What is in this file? Encoding, delimiter, rows, invalid rows, column types.
hoppin inspect sales_202611.csv
```

For a faster binary, build from a clone with profile-guided optimization (Python 3 and `rustup component add llvm-tools` needed): `python3 scripts/pgo_build.py build` writes `target/release/hoppin`.

```text
File           sales_202611.csv (63.0 MB)
Encoding       cp932 (only encoding without invalid bytes)
Delimiter      comma (,)
Header         yes
Rows           1,000,000
Columns        8
Invalid rows   0
Mojibake rows  0
Period         202611

Columns:
  name        type            nulls  max chars
  invoice_no  string              0         10
  sale_date   date                0         10
  quantity    integer             0          2
  ...
```

```sh
# CP932 → UTF-8 for Snowflake; rows that cannot be converted go to rejects.csv
hoppin convert sales_202611.csv out.csv --to utf-8 --reject rejects.csv

# UTF-8 → CP932 for Excel on Windows, mapping characters CP932 lacks (such as U+301C wave dash) to their CP932 equivalents
hoppin convert data.csv for_excel.csv --to cp932 --cp932-compat --crlf
```

Inputs may be gzip-compressed (`.csv.gz`), and patterns such as `'data/*.csv'` are expanded by Hoppin on every OS (a pattern that matches nothing is an error). `hoppin doctor` prints the version, OS and supported encodings for bug reports.

Options: `--encoding` (default: auto-detect), `--lang ja|zh-Hans|zh-Hant|ko|hu|de|...` (helps tell legacy encodings apart), `--locale hu|de|en-US|...` or `--decimal comma` / `--date-order dmy` (European numbers and dates such as `1.234,56` and `16.12.2026`; Hungarian `2026.12.16.` is always read), `--delimiter`, `--header auto|yes|no`, `--null`, `--normalize-width`, `--json`, `--fail-on-invalid`. See `hoppin inspect --help` and `hoppin convert --help`.

Codes with leading zeros (`007`, `0120…`) stay text, so postal codes and product codes are never turned into numbers. Amounts written as `1,234`, `(1,234)`, `▲1,234`, `△1,234` or `¥1,234` are recognized as exact decimals (never floating point). `--type amount=decimal` fixes a column's type and counts values that do not fit; `--empty-is-text` keeps empty fields as empty strings instead of NULL.

Compare two CSV outputs by parsed fields with `hoppin compare-csv` ([details](docs/compare-csv.md)). The web UI also compares local CSV and TSV fields; its size limits and strict quoting rules differ from the CLI ([web comparison](docs/output-comparison.md)).

## Excel files

`hoppin inspect` and `hoppin convert` read Excel files too (`.xlsx`, `.xlsm`, `.xlsb`, `.xls`, `.ods`), including files Apache POI cannot open: Strict OOXML, Excel 95 `.xls` with a code page, `.xls` files that are really HTML or CSV, password-protected workbooks, and Japanese era date formats. `hoppin convert old.xls out.xlsx` writes `.xlsx` with date cells, a frozen header and CJK fonts. See [Excel compatibility](docs/excel-compat.md).

## Loading into Snowflake and databases

Reload only the chosen months of monthly files, safely: the files are loaded into a stage table and checked first (rows outside the period, empty months, exact totals), then the months are deleted and inserted in one transaction, with a load history and webhook notifications.

```sh
# Dry run: print the SQL
hoppin replace-plan --table SALES.PUBLIC.SALES_DETAIL --month-column TARGET_MONTH \
  --columns TARGET_MONTH,SALE_DATE,AMOUNT --sum-columns AMOUNT \
  --period this-month,last-month 'data/sales_detail_*.xlsx'

# Run it on Snowflake (connection settings from HOPPIN_SNOWFLAKE_* variables)
hoppin replace --execute ...same options... --skip-unchanged --notify-failure https://hooks.slack.com/...

# PostgreSQL / MySQL / MariaDB / SQLite (URL in HOPPIN_DB_URL)
hoppin db load --mode replace ...same options...
```

See [Period replace](docs/period-replace.md), [Snowflake](docs/snowflake.md), [Databases](docs/databases.md) and [Notifications](docs/notifications.md).

## Pipelines and workflows

A pipeline is a TOML file of steps: inputs, transforms and outputs, run as a graph with branches, merges and error routes. A workflow runs pipelines, child workflows, SQL and file actions in order.

```toml
format = 1
name = "monthly sales"

[parameters]
YM = "202611"

[[steps]]
name = "sales"
type = "excel-input"
file = "data/sales_detail_${YM}.xlsx"

[[steps]]
name = "valid rows"
type = "filter"
condition = "AMOUNT >= 0"

[[steps]]
name = "output"
type = "csv-output"
file = "out/sales_${YM}.csv"
```

```sh
hoppin run sales.toml --param YM=202612     # run a pipeline or a workflow
hoppin run --check sales.toml               # check every step's columns; write nothing
hoppin run --json --env-file prod.env monthly.toml
hoppin vars --env-file prod.env monthly.toml  # every value it would run with, and where it came from
```

- **Steps**: CSV, Excel and database inputs and outputs; `select`, `rename`, `cast`, `filter`, `calc` (exact decimal arithmetic and more than 50 functions), `map`, `if-null`; `sort`, `group-by`, `unique`; `join`, `lookup`, `db-lookup`; `switch`, `append`; `validate`; `sequence`, `split`, `split-rows`, `json-explode` (JSON arrays into rows); `pivot`, `unpivot`; `window` (`lag` / `lead`); `diff` (identical / changed / new / deleted); `dimension` (slowly changing dimension, type 2). Steps that hold rows stay within `memory` (default 256 MB) and spill to temporary files beyond it.
- **Checked outputs**: file and database outputs are prepared before finalization. Multiple outputs commit in sequence, so a commit failure can leave earlier outputs written. Workflow actions and external API calls can also have effects before a later failure; inspect run history before retrying.
- **Workflows**: run a pipeline or child workflow, SQL, check / copy / move / delete files, check web sites (status, certificate expiry), create folders, log, wait, notify a webhook, success, fail; hops on success, failure or always; `retries`, `retry-wait` and `parallel = true` branches.
- **Variables**: `--param`, then environment variables, then `--env-file`, then the file's defaults; `${NAME:-text}` fallbacks. Secrets are masked in `hoppin vars`.
- **Results**: exit status 0 (success), 2 (rows rejected) or 1 (error); `--json` prints the result as JSON for schedulers and scripts.

See [Pipeline definitions](docs/pipelines.md), [Workflows](docs/workflows.md) and [Pipeline tests](docs/tests.md) (`hoppin test`: compare a step's rows with expected CSV files). `hoppin run --check` and the web editor also warn about likely design mistakes, such as a failure that the result hides or rows added twice; see [Design check](docs/design-check.md). Upgrading is covered by the [compatibility policy](docs/compatibility.md).

To review Git changes to definition candidates, use `hoppin git status` ([details](docs/git-status.md)).

`hoppin lineage` and the Map page of the Web UI show which tables and files each job reads and writes, and what depends on what ([details](docs/lineage.md)).

## Python

```python
import hoppin

hoppin.run("sales.toml", params={"YM": "202611"})        # run a pipeline or workflow
hoppin.import_hop("sales.hpl").run(params={"YM": "202611"})  # import an Apache Hop file and run it
df = hoppin.read_excel("sales.xlsx", sheet="Detail").to_pandas()
(hoppin.scan_csv("orders.csv", encoding="cp932")         # build a pipeline
    .cast(amount="decimal(12,0)")
    .group_by(["branch"], total="sum(amount)")
    .write_db("postgres://app:${PG_PASSWORD}@db/sales", "branch_totals", mode="upsert"))
```

The rows stay in Hoppin's engine until you ask for them; tables convert to pandas, Polars or Arrow. See [Python](docs/python.md).

## Moving from Apache Hop

Follow the [Apache Hop migration tutorial](docs/hop-migration-tutorial.md) to import a sample pipeline and compare its CSV output in Hop and Hoppin.

```sh
hoppin hop analyze ./hop-project            # or a single .hpl / .hwf file
hoppin hop analyze --json --env dev-env.json ./hop-project
hoppin hop import sales.hpl                 # -> sales.hoppin.toml
hoppin hop import monthly.hwf               # a workflow and every pipeline it runs
hoppin run sales.hoppin.toml                # run the imported pipeline
hoppin hop compare --hop ~/tools/hop sales.hpl  # compare outputs of Hop and Hoppin
```

Reads every pipeline and workflow with the project settings (`project-config.json`, environment files, `metadata/rdbms` connections) and reports what it takes to move them to Hoppin: whether each pipeline and workflow is Ready, Ready with warnings, Partial, Planned or Unsupported with this version, each transform and action type with Hoppin's support, how many pipelines and workflows each roadmap phase covers, and settings to check (undefined variables, missing connections, pipelines that are run but do not exist). Nothing is changed or run. `hoppin hop import` converts a pipeline to a [pipeline definition](docs/pipelines.md) and a workflow to a [workflow](docs/workflows.md) (with every pipeline and workflow it runs) that `hoppin run` executes, and `hoppin hop compare` runs it on Hop and on Hoppin and compares the outputs. See [Moving from Apache Hop](docs/hop-migration.md) and how much of Hop's own sample projects Hoppin covers today in the [compatibility report](docs/hop-compat-report.md).

For an initial Pentaho Data Integration migration, `hoppin kettle analyze --json ./project` inventories `.ktr` and `.kjb` files and child references and reports trial-conversion results without writing files. Trial conversion does not establish behavioral equivalence. `hoppin kettle import file.ktr` converts a limited set of transformation steps, including CSV input with migration notes on formats and quoting, static database table input and output with explicit URL parameters, field selection and copying without metadata changes, conditional row routing, and Group By with migration notes on grouping and empty inputs, and `hoppin kettle import file.kjb` also converts supported local child jobs and transformations. Unsupported step types and several unsupported execution settings stop the import, and existing output files are not overwritten. For explicit shared connections, `--shared-objects /path/to/shared.xml` can be passed to `kettle analyze` and `kettle import`; only unambiguous native SQLite connections with a plain absolute path get a URL default, while other connections require a URL supplied at runtime. The generated definitions retain conversion notes; check their behavior against Pentaho before using them. Imports must be written in the input file's folder to preserve relative paths.


Check a whole project with `hoppin hop import --dry-run --json ./hop-project` before writing converted files. See the [project import guide](docs/hop-project-compatibility.ja.md) and [Snowflake migration guide](docs/hop-snowflake-migration-safety.ja.md) (Japanese).

For production migration, review the [Hop import policies](docs/hop-migration.md#reviewed-import-policies) and compare the [CSV results](docs/compare-csv.md) and [saved execution reports](docs/compare-runs.md). The [Snowflake migration guide](docs/hop-snowflake-migration-safety.ja.md) covers staged replacements and post-failure checks (Japanese).

## Web UI (preview)

Use **Recovery** to edit rejected rows from a captured run, validate the corrections, and preview output before replay. The [recovery guide](docs/recoverable-runs.md) covers the required inputs and results.

The step palette can search names in any supported UI language, regardless of the display language.

```sh
hoppin serve --open        # http://localhost:4580/
```

![A CSV file opened in the Web UI: detected as Windows-1252, 1,200 rows and 5 columns, with the type of each column and the first rows](docs/images/check-file.en.png)

To enable [structured HTTP request logs](docs/http-logging.md), start the server with `HOPPIN_HTTP_LOG=json`.

Drop a CSV / TSV file to see how Hoppin reads it: the detected encoding and how sure the guess is, the delimiter, column types, rows set aside, suspected mojibake and the first 200 rows. The encoding and delimiter can be changed on the page. Excel files (`.xlsx`, `.xlsm`, `.xlsb`, `.xls`, `.ods`) show the sheet itself with row numbers and column letters: switch sheets with the tabs, pick the header row by clicking its number, and drag over cells to read only that range (`B3:F200`), next to the table as Hoppin reads it.

The **Pipeline** page is a visual editor: add steps from the list, drag them into place, connect them (choosing which rows a hop carries: all, rows that match, rows that do not match, error rows) and fill in each step's settings. It opens Hoppin pipeline files and Apache Hop `.hpl` pipelines (drawn where Hop drew them), checks every change with Hoppin's own parser, and downloads a `.hoppin.toml` file for `hoppin run`. **Preview rows** on a step runs only that step and the steps before it and shows the first rows on each of its hops (nothing is written); **Run** runs the whole pipeline and shows the rows through each step on the canvas as it goes; past runs are listed under **History**, where they can be opened, run again or exported as CSV or JSON; they are kept for 90 days in `.hoppin/history.sqlite` in the folder `hoppin serve` was started in, without passwords (`--history FILE`, `--keep-days N`, `--no-history`). A failed run says whether it was rolled back or partly written (which outputs hold rows, and how a rerun recovers them). **Stop** requests cancellation; check the run history for outputs or external actions that have already completed. A failed workflow can be resumed from the action that failed, and every rejected row can be downloaded as CSV. **Schedules** runs the open pipeline or workflow every few minutes or hours, every day, on chosen weekdays or days of the month, including the nth or last weekday (at one or more times, or repeating between a start and an end time), or as a cron expression such as `0 9 * * 1-5`; the next starts are shown before saving while `hoppin serve` is running (starts missed while it was stopped are run once when it is back, or skipped, as each schedule says, and the schedule shows how many it missed); passwords are not saved with a schedule, so set them as environment variables for `hoppin serve` or keep them in the credential store. Connections can be saved for other pipelines, with their passwords kept in the computer's credential store (Keychain, Credential Manager, Secret Service; `--no-keychain` turns this off). **New** → **Workflow** edits and runs workflows on the same canvas; **New** also offers templates, and **Find** searches the pipelines in the folder; **Tests** lists the pipeline tests (`*.test.toml`) in the folder and runs them, showing the rows and columns that differ. Select, remove, rename and cast steps list the columns coming in, to pick, rename or type them in a table. Calc steps also offer an expression table: read input columns, click or drag them into expressions, insert conversion functions, and opt in to a live row and inferred-type preview; a failed run marks the step it stopped at; changes can be undone and redone (Ctrl+Z / Ctrl+Shift+Z), and the steps can be laid out automatically. Database connections (PostgreSQL, MySQL, MariaDB, SQLite) are set up in the editor with a connection test; passwords stay in the page and are never written to the file. Relative paths are read from the folder `hoppin serve` was started in. Text in the data is shown with the glyphs of its language (Japanese, Simplified / Traditional Chinese, Korean), and the UI is available in ja / en / zh-Hans / zh-Hant / ko. The server listens on `127.0.0.1` by default; `--host` can change this. When it listens beyond this computer it asks for an access token: a random one is printed as part of the URL at start, `HOPPIN_SERVE_TOKEN` sets a fixed one (16 or more letters, digits, `-` or `_`; with it set, loopback asks too), and `--no-auth` turns the check off. Programs send it as `Authorization: Bearer <token>`. The connection is plain HTTP, so put a TLS proxy in front of it on a network you do not trust. Pipeline steps may access configured external services. Cached input rows can be used to preview an edited step through a selected downstream step; the preview does not write the user output and stops if an intervening step needs an input outside the cache.

The editor can [suggest column renames](docs/column-suggestions.md) against a user-provided target list.

To keep `hoppin serve` running so schedules run without anyone starting it, `hoppin service install --folder DIR` starts it with the computer under your account: a systemd user unit on Linux, a launchd agent on macOS, a Task Scheduler task at boot on Windows (`--dry-run` shows what it would set up; `hoppin service uninstall` removes it). `hoppin serve --folder DIR` works in DIR instead of the current folder.

When several people use one `hoppin serve`, `hoppin users add NAME --admin` turns on sign-in with a user name and a password. Roles then say, per pipeline, workflow or folder, who may view, run and edit; each is switched on and off separately. See [Users and roles](docs/users.md).

Developing the UI: see [web/README.md](web/README.md).

Server [health and readiness endpoints](docs/server-readiness.md) report HTTP availability and configured history-store read readiness.

The [Library](docs/library.md) page lists every pipeline and workflow in the folder: search, filter by folder, tag or last result, sort, tag and move them.

The pipeline page also has an [AI chat](docs/ai-chat.md): Claude or OpenAI explains the open pipeline and proposes changes, which you review as a diff and apply. Add your API key under **Settings**.

## AI clients (MCP)

`hoppin mcp` is a [Model Context Protocol](https://modelcontextprotocol.io/) server on standard input / output, so Claude and other AI clients can inspect files, convert them, plan loads, check and run pipelines and workflows, and analyze and import Apache Hop projects with Hoppin. Claude Desktop (`claude_desktop_config.json`):

```json
{
  "mcpServers": {
    "hoppin": { "command": "hoppin", "args": ["mcp", "--root", "/Users/me/data"] }
  }
}
```

Claude Code: `claude mcp add hoppin -- hoppin mcp --root ~/data`

| Tool | What it does |
| --- | --- |
| `doctor` | version, encodings, connectors |
| `inspect` | how a CSV / TSV / Excel file is read (JSON) |
| `convert` | write a new CSV / .xlsx file (never overwrites) |
| `replace_plan` | Snowflake period replace, dry run |
| `db_check` | database settings that lose CJK text |
| `db_load_plan` | database load, dry run |
| `pipeline_check` | check a pipeline or workflow without running it (`hoppin run --check`) |
| `pipeline_preview` | preview a pipeline step using local inputs, with column types, counts and up to 100 sample rows per route |
| `hop_analyze` | what an Apache Hop project or file takes to move to Hoppin (JSON) |
| `hop_import` | turn a Hop pipeline, workflow or unit test into Hoppin definitions (new files only) |
| `pipeline_steps` | list pipeline and workflow types, roles and setting names |
| `pipeline_validate` | validate unsaved TOML or a structured editor model; optionally check one step with local data |
| `load_prepare`, `load_execute` | save a load plan for terminal review, then start the approved plan |
| `load_run_status`, `load_run_history` | read progress and results for reviewed loads |
| `run_execute`, `test_execute` | run a pipeline, workflow or its tests with `--allow-execute` in a session without `--review-dir` |

For example, call `pipeline_preview` with `{"definition":"sales.hoppin.toml","step":"Monthly totals"}`. It is available without `--allow-execute` and leaves the pipeline's destinations untouched. The preview uses a temporary directory, reads only local inputs within the configured roots, and takes parameter values from `params` and the definition defaults.

Call `pipeline_validate` with `source` (TOML text) or `pipeline` (the editor model). Include a `step` and optionally `base_dir` and `params` to check an actual local step, including warnings and rejected-row counts. A successful response contains the checked TOML. Without a step, validation checks the definition without reading input files.

For reviewed loads, start the server with `--root DATA --review-dir REVIEWS --allow-execute`. Use an existing private directory outside the data roots (on Unix, `chmod 700 REVIEWS`). Call `load_prepare` with `kind: "database"` and the `db_load_plan` arguments, or `kind: "snowflake"` and the `replace_plan` arguments. The operator runs `hoppin mcp review REVIEWS PLAN_ID` in their terminal and enters the plan ID after checking the SQL, input files, destination and affected periods. Then call `load_execute` with `plan_id` to start the load once. The worker verifies the current plan and loads copies of the reviewed input bytes. `load_run_status` and `load_run_history` read durable results, including the last phase and available rejected-row counts. This reviewed-load flow replaces `replace_execute` and `db_load_execute`. If a host stops while a run is in progress, reconcile the target before preparing another plan.

Safe by default: tools that change data are not offered unless the server is started with `--allow-execute`; every option is checked against a list per tool (a client cannot add `--execute`); `convert` and `hop_import` only write new files; `--root DIR` keeps every path inside the given folders, including the files a pipeline, workflow or test names and the definitions it runs (a path whose `${NAME}` is only known during the run is refused); workflows with `shell` actions are not run. Connection settings come only from the environment the client starts the server with (`HOPPIN_DB_URL`, `HOPPIN_SNOWFLAKE_*`, set in its `env`), so passwords stay out of the conversation.

## Documentation

For installation, command examples and Rust API links, see the [Hoppin CLI documentation](https://github.com/kent-tokyo/hoppin/blob/main/crates/hoppin-cli/README.md). Hoppin is published on [crates.io](https://crates.io/crates/hoppin).

## Repository layout

| Path | Role |
|---|---|
| `crates/hoppin-core` | Shared data model |
| `crates/hoppin-engine` | Execution engine |
| `crates/hoppin-hop` | Apache Hop (`.hpl` / `.hwf`) compatibility |
| `crates/hoppin-excel` | Excel input and `.xlsx` output |
| `crates/hoppin-csv` | CSV / text files |
| `crates/hoppin-encoding` | Multilingual text and encodings |
| `crates/hoppin-snowflake` | Snowflake connector |
| `crates/hoppin-db` | PostgreSQL / MySQL / MariaDB / SQLite connector |
| `crates/hoppin-server` | Web UI server and API (Axum, UI embedded) |
| `crates/hoppin-cli` | CLI (`hoppin` package and binary) |
| `crates/hoppin-python` | Python package `hoppin` (PyO3 + maturin) |
| `web/` | Web UI (Svelte 5 + TypeScript) |
| `packaging/windows/` | `start-hoppin.bat` and the Windows zip readme |
| `benchmarks/` | [Benchmarks](benchmarks/README.md): results, targets, scripts |
| `fixtures/` | CJK test files per encoding, Hop compatibility fixtures |
| `docs/` | Specs and design notes |
| `ROADMAP.md` | [Roadmap](ROADMAP.md) |
| `CHANGELOG.md` | [Changelog](CHANGELOG.md) |
| `context.md` | Status, design decisions, open issues |

## Build

```sh
cargo build --workspace
cargo test --workspace
cargo run -p hoppin -- --version
```

## License

Apache License 2.0. See [LICENSE](LICENSE).
