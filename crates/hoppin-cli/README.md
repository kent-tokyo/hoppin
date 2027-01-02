# Hoppin: a lightweight, fast Rust ETL tool

Hoppin is an ETL command-line tool written in Rust. One binary, with no JVM,
runs data pipelines and workflows: it reads CSV, Excel, JSON, and Parquet files,
databases, and REST APIs, transforms the rows, and loads them into Snowflake,
PostgreSQL, MySQL, SQL Server, Oracle, SQLite, or files.

- **Data pipelines in TOML**: filter, join, aggregate, pivot, and validate rows, or build the same pipeline in the web editor.
- **Snowflake and database loading**: bulk loads, upserts, incremental reads, and replacing only the chosen months or days in one transaction.
- **Excel and CSV as businesses send them**: old `.xls` files, title rows above the table, and legacy encodings such as Shift_JIS (CP932), GB18030, and Big5.
- **Protection against lost and duplicated rows**: the critical logic of reloads, incremental loads and recovery is checked with TLA+ and Lean 4 ([what is checked](https://github.com/kent-tokyo/hoppin/blob/main/docs/data-integrity.md)).
- **Pure Rust by design**: Hoppin's own code is all Rust, and the `csv` and `excel` library features build without a C compiler. Some dependencies of the full command still contain C ([which and why](https://github.com/kent-tokyo/hoppin/blob/main/docs/native-code.md)).
- **Apache Hop migration**: assess and import `.hpl` pipelines and `.hwf` workflows. Pentaho, Talend, and KNIME files can be imported too.

See the [benchmarks](https://github.com/kent-tokyo/hoppin/blob/main/benchmarks/README.md)
for run time and peak memory compared with Apache Hop.

[Website](https://hoppin-data.com/) ·
[日本語の使い方](https://github.com/kent-tokyo/hoppin/blob/main/README_ja.md) ·
[简体中文使用指南](https://github.com/kent-tokyo/hoppin/blob/main/README_zh-Hans.md)

![The Hoppin pipeline editor after a run: a sales CSV file is filtered and totaled by branch, the totals go to Excel and the returns to CSV, with the row count under each step and a preview of the totals](https://raw.githubusercontent.com/kent-tokyo/hoppin/main/docs/images/pipeline-editor.en.png)

## Install Hoppin

```sh
cargo install hoppin --locked
hoppin --version
```

For the Web UI on Windows x64, download and extract the ZIP, then double-click `start-hoppin.bat` next to `hoppin.exe`. The default browser opens at `http://localhost:4580/`. Close the console window to stop Hoppin. [Latest Windows ZIP](https://github.com/kent-tokyo/hoppin/releases/latest).
See `hoppin --help` for the command list and `hoppin convert --help` for conversion options.

## Run your first ETL pipeline

Save some sales data as `sales.csv`:

```csv
date,branch,amount
2026-11-01,Tokyo,1200
2026-11-01,Osaka,-50
2026-11-02,Tokyo,800
2026-11-02,Osaka,300
```

Describe the pipeline in `sales.toml`. Steps run in the order written:

```toml
format = 1
name = "Sales by branch"

[[steps]]
name = "Read sales"
type = "csv-input"
file = "sales.csv"

[[steps]]
name = "Drop refunds"
type = "filter"
condition = "amount > 0"

[[steps]]
name = "Total by branch"
type = "group-by"
group = ["branch"]
aggregates = { total = "sum(amount)", sales = "count()" }

[[steps]]
name = "Write totals"
type = "csv-output"
file = "totals.csv"
```

```sh
hoppin run --check sales.toml   # check the columns of every step; write nothing
hoppin run sales.toml
```

`totals.csv` now holds one row per branch:

```csv
branch,total,sales
Osaka,300,1
Tokyo,2000,2
```

To load a database instead, change the last step to `db-output` with a `url` and
a `table`. `hoppin serve --open` opens the web editor for the pipelines in the current folder.

## Load CSV or Excel files into Snowflake

To replace only November 2026 in the target table with the rows of the file:

```sh
hoppin replace --table SALES.PUBLIC.SALES_DETAIL --date-column SALE_DATE \
  --columns SALE_DATE,BRANCH,AMOUNT --sum-columns AMOUNT \
  --period 202611 sales_202611.csv
```

Without `--execute` the command only prints the SQL. With it, Hoppin loads a
temporary table, checks the rows, and swaps the month in one transaction. The
[Snowflake guide](https://github.com/kent-tokyo/hoppin/blob/main/docs/snowflake.md)
covers connection settings and bulk loads through a stage. `hoppin db load` does
the same for [PostgreSQL, MySQL, and other databases](https://github.com/kent-tokyo/hoppin/blob/main/docs/databases.md).

## Use Hoppin from AI clients (MCP)

`hoppin mcp` is a [Model Context Protocol](https://modelcontextprotocol.io/)
server. After `cargo install hoppin --locked`, for Claude Code:

```sh
claude mcp add hoppin -- hoppin mcp --root ~/data
```

Without Rust, open the `.mcpb` file of the
[latest release](https://github.com/kent-tokyo/hoppin/releases/latest) in Claude
Desktop or another client that installs MCPB bundles.

The client can inspect and convert files, preview pipelines, plan loads and
import Apache Hop files. Tools that run loads or pipelines are off unless you add
`--allow-execute`. See the [MCP guide](https://github.com/kent-tokyo/hoppin/blob/main/docs/mcp.md).

MCP Registry name: `mcp-name: io.github.kent-tokyo/hoppin`

## ETL guides

| Task | Guide |
| --- | --- |
| Build TOML pipelines from files, SQL queries, and REST APIs | [ETL pipeline definitions](https://github.com/kent-tokyo/hoppin/blob/main/docs/pipelines.md) |
| Run pipelines and other actions in sequence | [Workflow definitions](https://github.com/kent-tokyo/hoppin/blob/main/docs/workflows.md) |
| Configure a Snowflake connection and load files | [Snowflake connector](https://github.com/kent-tokyo/hoppin/blob/main/docs/snowflake.md) |
| Resume database writes or replay rejected rows | [Recoverable database runs](https://github.com/kent-tokyo/hoppin/blob/main/docs/recoverable-runs.md) |
| Check database support and load or export rows | [Database connectors](https://github.com/kent-tokyo/hoppin/blob/main/docs/databases.md) |
| Compare two saved run reports without executing the jobs | [Execution report comparison](https://github.com/kent-tokyo/hoppin/blob/main/docs/compare-runs.md) |
| Check a migration with one verdict from run reports and CSV outputs | [Migration verification](https://github.com/kent-tokyo/hoppin/blob/main/docs/verify-migration.md) |
| Compare the parsed fields of two CSV outputs | [CSV output comparison](https://github.com/kent-tokyo/hoppin/blob/main/docs/compare-csv.md) |
| Run Hoppin from Python or return data to pandas, Polars or Arrow | [Python API guide](https://github.com/kent-tokyo/hoppin/blob/main/docs/python.md) |

## Inspect a CSV and convert it from CP932 to UTF-8

Start with a CSV saved as CP932, such as a file exported from Excel on Windows.

```sh
hoppin inspect --encoding cp932 sales.csv
hoppin convert --encoding cp932 sales.csv sales-utf8.csv --to utf-8
hoppin inspect --encoding utf-8 sales-utf8.csv
```

The first command reports the delimiter, row counts and inferred column types.
The second writes a UTF-8 CSV at a new path. The last command inspects the result.
Omit `--encoding` to let Hoppin detect the input encoding.

## Convert an Excel worksheet to CSV

```sh
hoppin inspect report.xlsx
hoppin convert report.xlsx report.csv --sheet Detail
```

Use the sheet name shown by `inspect` in place of `Detail`. See which workbook
formats Hoppin can read in the [Excel compatibility guide](https://github.com/kent-tokyo/hoppin/blob/main/docs/excel-compat.md).

## Assess an Apache Hop project before migrating

```sh
hoppin hop analyze ./hop-project
```

Start with the report to see which Hop transforms and actions need attention.
The [Apache Hop migration tutorial](https://github.com/kent-tokyo/hoppin/blob/main/docs/hop-migration-tutorial.md)
walks through importing a sample and comparing the CSV output with Hop. See the
[migration reference](https://github.com/kent-tokyo/hoppin/blob/main/docs/hop-migration.md)
for command options and supported transforms.

## Use Hoppin as a Rust library

The `hoppin` crate is also the library. Turn off the default feature, which
builds the command line tool and its web UI, and choose the parts you need:

```toml
[dependencies]
hoppin = { version = "0.8", default-features = false, features = ["pipeline"] }
```

```rust,no_run
use hoppin::pipeline::{Pipeline, RunOptions};

fn main() -> Result<(), hoppin::Error> {
    let pipeline = Pipeline::open("sales.hoppin.toml")?;
    let report = pipeline.run(&RunOptions::new().param("YM", "202611"))?;
    println!("{} rows written", report.rows_written);
    Ok(())
}
```

| Feature | Modules | Use case |
| --- | --- | --- |
| `pipeline` | [`pipeline`](https://docs.rs/hoppin/latest/hoppin/pipeline/), [`workflow`](https://docs.rs/hoppin/latest/hoppin/workflow/) | Check and run definition files, or collect the rows in memory |
| `csv` | [`csv`](https://docs.rs/hoppin/latest/hoppin/csv/) | Read, inspect and write CSV in legacy text encodings |
| `excel` | [`excel`](https://docs.rs/hoppin/latest/hoppin/excel/) | Read, inspect and write Excel files |
| `db` | [`db`](https://docs.rs/hoppin/latest/hoppin/db/) | Query SQL databases and stream the rows |
| `hop` | [`hop`](https://docs.rs/hoppin/latest/hoppin/hop/) | Analyze or import Apache Hop definitions |
| `full` | All of the above | |
| `ldap`, `mongodb` | | Adds these connectors to pipelines |

See the [Rust library guide](https://github.com/kent-tokyo/hoppin/blob/main/docs/rust.md)
for examples. The `hoppin-*` crates hold the implementation. Their APIs can
change in any minor release, so prefer `hoppin` when it has what you need.
