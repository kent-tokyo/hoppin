# Hoppin

[![Latest release](https://img.shields.io/github/v/release/kent-tokyo/hoppin?label=release)](https://github.com/kent-tokyo/hoppin/releases/latest)
[![crates.io version](https://img.shields.io/crates/v/hoppin)](https://crates.io/crates/hoppin)
[![PyPI version](https://img.shields.io/pypi/v/hoppin)](https://pypi.org/project/hoppin/)
[![CI](https://github.com/kent-tokyo/hoppin/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/kent-tokyo/hoppin/actions/workflows/ci.yml)
[![codecov](https://codecov.io/gh/kent-tokyo/hoppin/graph/badge.svg)](https://codecov.io/gh/kent-tokyo/hoppin)
[![Ask DeepWiki](docs/assets/ask-deepwiki.svg)](https://deepwiki.com/kent-tokyo/hoppin)

English | [Japanese](README_ja.md) | [Simplified Chinese](README_zh-Hans.md)

Website: [hoppin-data.com](https://hoppin-data.com/)

**A lightweight, fast Rust ETL tool in a single binary.** Hoppin is also a migration target for Apache Hop: it loads CSV, Excel, JSON, Parquet, databases and REST APIs into Snowflake, PostgreSQL, MySQL, SQL Server, Oracle and more, runs pipelines and workflows imported from Hop, and reloads a chosen period of data safely. It is built to prevent lost and duplicated rows, with its critical logic checked by [formal methods](docs/data-integrity.md) (TLA+ and Lean 4). It reads business files in any encoding, with first-class support for Chinese, Japanese and Korean data.

![The Hoppin pipeline editor after a run: a sales CSV file is filtered and totaled by branch, the totals go to Excel and the returns to CSV, with the row count under each step and a preview of the totals](docs/images/pipeline-editor.en.png)

> Hoppin is in development (0.x; the current release is 0.8.44). Everything below works today unless it is marked as a preview; see [ROADMAP.md](ROADMAP.md) for what comes next and [CHANGELOG.md](CHANGELOG.md) for what changed in each release.

## Moving from another tool

`hoppin migrate ./project` reports what converts, without writing anything. See [Moving from another ETL tool](docs/migration.md).

| You use | Start with |
|---|---|
| Apache Hop | `hoppin hop analyze` ([guide](docs/hop-migration.md)) |
| Pentaho Data Integration | `hoppin kettle analyze` ([guide](docs/pentaho.md)) |
| Talend Studio | `hoppin talend analyze` ([guide](docs/talend.md)) |
| KNIME | `hoppin knime analyze` ([guide](docs/knime.md)) |

Hop has the widest coverage; Talend and KNIME cover basic file and database jobs only.

## Why Hoppin

- **Light and fast**: one binary, no JVM; in our [benchmark](benchmarks/README.md) six Apache Hop pipelines, imported unedited, run 6.4–25× faster than in Hop at 1 million rows (Excel: 100,000) and 3.6–7.0× faster at 10 million, and a 10 GB CSV file converts in 42 seconds with 13 MiB of memory.
- **Pure Rust by design**: Hoppin's own code is all Rust, and its CSV and Excel readers build without a C compiler, dependencies included. The full command still contains three C libraries, such as SQLite and AWS-LC, through its dependencies: [what they are and why](docs/native-code.md).
- **A migration target for Apache Hop**: `hoppin hop analyze` reports what a Hop project needs to move, `hoppin hop import` turns `.hpl` / `.hwf` files into Hoppin pipelines and workflows, and `hoppin hop compare` checks the outputs match.
- **Files to databases and warehouses**: CSV, Excel (including files Apache POI cannot open), JSON, Parquet, Avro, fixed-width, DBF, Access, Arrow, SAS, SPSS, Stata, shapefiles, GeoJSON, GeoPackage, LTSV, mainframe (EBCDIC) files with COBOL copybooks, log files, zip / 7z / tar / LZH archives, Elasticsearch / OpenSearch, Trino, REST APIs, S3, Azure Blob, Google Cloud Storage, SFTP and FTP(S) into Snowflake, PostgreSQL, MySQL / MariaDB, SQL Server, Oracle, SQLite, ClickHouse, Firebird, Cassandra / ScyllaDB and DynamoDB, with bulk loads, upsert and incremental reads.
- **Safe reloads**: replace only the chosen months (or days) in one transaction, after checking the new data, with a load history and webhook notifications.
- **Checked against lost and duplicated rows**: stops, retries and concurrent runs of the critical steps are model-checked with TLA+, and period selection, replacement and rounding are proved in Lean 4 and compared with the program. See [what is checked and what is not](docs/data-integrity.md).
- **Pipelines, workflows and a web editor**: joins, lookups, aggregates, pivots, slowly changing dimensions, retries and schedules, in a TOML file or on a visual canvas.

## When Hoppin fits, and when it does not

Hoppin fits when you:

- run batch jobs that read CSV, Excel, JSON, Parquet or databases and load a database or warehouse;
- reload monthly files safely, replacing only the chosen period;
- handle Japanese, Chinese, Korean or European business data in old encodings;
- want to move Apache Hop projects to a single binary without a JVM.

Look elsewhere when you:

- need real-time stream processing or execution across several machines;
- analyze data with DataFrames in code (at 1 million rows Polars and DuckDB are faster in our [benchmark](benchmarks/README.md));
- need a stable 1.0 product (Hoppin is 0.x), or Apache Hop transforms that Hoppin does not import.

Hoppin (two p's) is not related to Hopin, the online events company.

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

`hoppin inspect` and `hoppin convert` read Excel files too (`.xlsx`, `.xlsm`, `.xlsb`, `.xls`, `.ods`), including files Apache POI cannot open: Strict OOXML, Excel 95 `.xls` with a code page, `.xls` files that are really HTML or CSV, and Japanese era date formats. It also opens password-protected workbooks. `hoppin convert old.xls out.xlsx` writes `.xlsx` with date cells, a frozen header and CJK fonts. See [Excel compatibility](docs/excel-compat.md).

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

- **Steps**: CSV, Excel and database inputs and outputs; `select`, `rename`, `cast`, `filter`, `calc` (exact decimal arithmetic and more than 50 functions), `map`, `if-null`; `sort`, `group-by`, `unique`; `sql` (a `SELECT` over the rows); `join`, `lookup`, `db-lookup`; `switch`, `append`; `validate`; `sequence`, `split`, `split-rows`, `json-explode` (JSON arrays into rows); `pivot`, `unpivot`; `window` (`lag` / `lead`); `diff` (identical / changed / new / deleted); `dimension` (slowly changing dimension, type 2). Steps that hold rows stay within `memory` (default 256 MB) and spill to temporary files beyond it.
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

Rust projects can run the same definitions with the `hoppin` crate. See [Using Hoppin from Rust](docs/rust.md).

## Moving from Apache Hop

`hop import` converts <!-- hop-import-rate -->70.6 %<!-- /hop-import-rate --> of the pipelines and workflows in Apache Hop 2.20's own integration tests ([compatibility report](docs/hop-compat-report.md)).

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

`hoppin kettle analyze` and `hoppin kettle import` convert Pentaho Data Integration (Kettle) transformations and jobs. See [Pentaho import](docs/pentaho.md).

Check a whole project with `hoppin hop import --dry-run --json ./hop-project` before writing converted files. See the [project import guide](docs/hop-project-compatibility.md) and [Snowflake migration guide](docs/hop-snowflake-migration-safety.md).

For production migration, review the [Hop import policies](docs/hop-migration.md#reviewed-import-policies) and compare the [CSV results](docs/compare-csv.md) and [saved execution reports](docs/compare-runs.md). The [Snowflake migration guide](docs/hop-snowflake-migration-safety.md) covers staged replacements and post-failure checks.

## Web UI (preview)

```sh
hoppin serve --open        # http://localhost:4580/
```

![A CSV file opened in the Web UI: detected as Windows-1252, 1,200 rows and 5 columns, with the type of each column and the first rows](docs/images/check-file.en.png)

Check how a CSV, TSV or Excel file is read, build and run pipelines and workflows on a visual canvas, preview rows, follow run history, set schedules, recover rejected rows, and manage users and roles. The UI is available in ja / en / zh-Hans / zh-Hant / ko. The server listens on `127.0.0.1` by default. See the [Web UI guide](docs/web-ui.md), including [access and network settings](docs/web-ui.md#access-and-network).

## AI clients (MCP)

`hoppin mcp` is a [Model Context Protocol](https://modelcontextprotocol.io/) server, so Claude and other AI clients can inspect files, plan loads, check and run pipelines and import Apache Hop projects. Tools that change data are off unless you start it with `--allow-execute`. See [AI clients (MCP)](docs/mcp.md).

```sh
claude mcp add hoppin -- hoppin mcp --root ~/data
```

The server is in the [MCP Registry](https://registry.modelcontextprotocol.io/) as `io.github.kent-tokyo/hoppin`. For Claude Desktop and other clients that install MCPB bundles, download `hoppin-<version>.mcpb` from the [latest release](https://github.com/kent-tokyo/hoppin/releases/latest) and open it; Rust is not needed.

![MCP tool calls checking an Excel to MySQL load](docs/images/mcp-excel-to-mysql.gif)

## Examples

[Sample projects](examples/README.md) with input files and expected results: [Excel to MySQL](examples/excel-to-mysql/README.md), [Apache Hop migration](examples/hop-migration/README.md), [Pentaho migration](examples/pentaho-migration/README.md), [data quality checks](examples/data-quality/README.md) and [Japanese CP932 business data](examples/japanese-cp932/README.md).

## Documentation

All guides are listed in the [documentation index](docs/README.md).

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
