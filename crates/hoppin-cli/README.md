# Hoppin CLI for CSV and Excel ETL

Hoppin is a command-line ETL tool written in Rust. Use it to inspect CSV and
Excel files, convert legacy text encodings such as Shift_JIS (CP932), and load
data into Snowflake or a database. It can also assess and import Apache Hop
pipelines (`.hpl`) and workflows (`.hwf`).

[日本語の使い方](https://github.com/kent-tokyo/hoppin/blob/main/README_ja.md) ·
[简体中文使用指南](https://github.com/kent-tokyo/hoppin/blob/main/README_zh-Hans.md)

## Install Hoppin

```sh
cargo install hoppin --locked
hoppin --version
```

For the Web UI on Windows x64, download and extract the ZIP, then double-click `start-hoppin.bat` next to `hoppin.exe`. The default browser opens at `http://localhost:4580/`. Close the console window to stop Hoppin. [Latest Windows ZIP](https://github.com/kent-tokyo/hoppin/releases/latest).
See `hoppin --help` for the command list and `hoppin convert --help` for conversion options.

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

## Run pipelines and load data

| Task | Guide |
| --- | --- |
| Define file inputs, transformations and outputs in TOML | [ETL pipeline definitions](https://github.com/kent-tokyo/hoppin/blob/main/docs/pipelines.md) |
| Run pipelines and other actions in sequence | [Workflow definitions](https://github.com/kent-tokyo/hoppin/blob/main/docs/workflows.md) |
| Configure a Snowflake connection and load files | [Snowflake connector](https://github.com/kent-tokyo/hoppin/blob/main/docs/snowflake.md) |
| Resume database writes or replay rejected rows | [Recoverable database runs](https://github.com/kent-tokyo/hoppin/blob/main/docs/recoverable-runs.md) |
| Check database support and load or export rows | [Database connectors](https://github.com/kent-tokyo/hoppin/blob/main/docs/databases.md) |
| Compare the parsed fields of two CSV outputs | [CSV output comparison](https://github.com/kent-tokyo/hoppin/blob/main/docs/compare-csv.md) |
| Run Hoppin from Python or return data to pandas, Polars or Arrow | [Python API guide](https://github.com/kent-tokyo/hoppin/blob/main/docs/python.md) |

## Rust API reference

The `hoppin` package installs the CLI. For Rust code, depend on the component
crate for the part you want to use.

| Use case | Crates |
| --- | --- |
| Read or write CSV and handle legacy text encodings | [hoppin-csv](https://docs.rs/hoppin-csv), [hoppin-encoding](https://docs.rs/hoppin-encoding) |
| Inspect or convert Excel files | [hoppin-excel](https://docs.rs/hoppin-excel) |
| Analyze or import Apache Hop definitions | [hoppin-hop](https://docs.rs/hoppin-hop) |
| Work with pipelines and the shared data model | [hoppin-engine](https://docs.rs/hoppin-engine), [hoppin-core](https://docs.rs/hoppin-core) |
| Connect to databases or Snowflake | [hoppin-db](https://docs.rs/hoppin-db), [hoppin-snowflake](https://docs.rs/hoppin-snowflake) |
| Embed the local HTTP API and web UI | [hoppin-server](https://docs.rs/hoppin-server) |
