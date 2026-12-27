# Hoppin — Lightweight, fast ETL in Rust

Run data pipelines and workflows from a single command-line binary without a
JVM. Read from databases, REST APIs, and files such as CSV, Excel, JSON, and
Parquet. Join, filter, or aggregate the data, then write files or load it into
Snowflake, PostgreSQL, MySQL, SQL Server, Oracle, or SQLite.

Hoppin handles multilingual data and legacy encodings such as CP932. It can
assess and import Apache Hop pipelines (`.hpl`) and workflows (`.hwf`).
See the [benchmarks](https://github.com/kent-tokyo/hoppin/blob/main/benchmarks/README.md)
for runtime and peak memory on specific CSV workloads.

[Website](https://hoppin-data.com/) ·
[日本語の使い方](https://github.com/kent-tokyo/hoppin/blob/main/README_ja.md) ·
[简体中文使用指南](https://github.com/kent-tokyo/hoppin/blob/main/README_zh-Hans.md)

![The Hoppin pipeline editor after a run: a sales CSV file is filtered, totaled by branch and written to CSV files, with the row count under each step and a preview of the totals](https://raw.githubusercontent.com/kent-tokyo/hoppin/main/docs/images/pipeline-editor.en.png)

## Install Hoppin

```sh
cargo install hoppin --locked
hoppin --version
```

For the Web UI on Windows x64, download and extract the ZIP, then double-click `start-hoppin.bat` next to `hoppin.exe`. The default browser opens at `http://localhost:4580/`. Close the console window to stop Hoppin. [Latest Windows ZIP](https://github.com/kent-tokyo/hoppin/releases/latest).
See `hoppin --help` for the command list and `hoppin convert --help` for conversion options.

## Run pipelines and load data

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
