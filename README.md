# Hoppin

[![CI](https://github.com/kent-tokyo/hoppin/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/kent-tokyo/hoppin/actions/workflows/ci.yml)
[![codecov](https://codecov.io/gh/kent-tokyo/hoppin/graph/badge.svg)](https://codecov.io/gh/kent-tokyo/hoppin)

English | [日本語](README_ja.md)

**The CJK-first ETL tool.** Hoppin is a lightweight, fast ETL tool written in Rust, built for Chinese, Japanese and Korean business data and designed as a migration target for Apache Hop.

> Hoppin is in early development (0.x). The features below are the design goals; see [ROADMAP.md](ROADMAP.md) for what is planned and when.

## Why Hoppin for CJK data

- **Legacy encodings, detected and converted**: Shift_JIS / CP932, EUC-JP, GBK / GB18030, Big5, EUC-KR / CP949, European code pages (Windows-1250 for Hungarian / Polish / Czech, Windows-1252 / Latin-1, ISO-8859-2, Cyrillic, Greek, Turkish, Baltic), UTF-16 and UTF-8 with or without BOM, read as a stream in constant memory (0.1.0).
- **No mojibake, no silent data loss**: invalid bytes and characters the target encoding cannot hold are reported with their line, never dropped or replaced with `?`; values that look like mojibake (`縺ゅ≠`) are flagged (0.1.0).
- **CJK identifiers in Snowflake**: Japanese / Chinese / Korean table and column names are quoted and kept as-is (SQL generation implemented; execution planned for 0.2.0).
- **Full-width / half-width normalization**: optional `ＡＢＣ１２３` → `ABC123`, `ｶﾞｲﾄﾞ` → `ガイド`; the CP932 "wave dash" problem (`〜` vs `～`) handled on output (0.1.0).
- **Japanese era dates**: `令和8年11月4日`, `令和元年5月1日`, `R8.11.4` are recognized as dates (0.1.0).
- **UI in Japanese, English, Simplified Chinese, Traditional Chinese and Korean** (planned for 0.4.0).

## Quick start: CSV files (0.1.0)

```sh
cargo install hoppin

# What is in this file? Encoding, delimiter, rows, invalid rows, column types.
hoppin inspect 売上明細表_202611.csv
```

```text
File           売上明細表_202611.csv (63.0 MB)
Encoding       cp932 (only encoding without invalid bytes)
Delimiter      comma (,)
Header         yes
Rows           1,000,000
Columns        8
Invalid rows   0
Mojibake rows  0
Period         202611

Columns:
  name      type            nulls  max chars
  伝票番号  string              0         10
  売上日    date                0         10
  数量      integer             0          2
  ...
```

```sh
# CP932 → UTF-8 for Snowflake; rows that cannot be converted go to rejects.csv
hoppin convert 売上明細表_202611.csv out.csv --to utf-8 --reject rejects.csv

# UTF-8 → CP932 for Excel on Windows, mapping 〜 − to ～ －
hoppin convert data.csv for_excel.csv --to cp932 --cp932-compat --crlf
```

Inputs may be gzip-compressed (`.csv.gz`), and patterns such as `'data/*.csv'` are expanded by Hoppin on every OS (a pattern that matches nothing is an error). `hoppin doctor` prints the version, OS and supported encodings for bug reports.

Options: `--encoding` (default: auto-detect), `--lang ja|zh-Hans|zh-Hant|ko|hu|de|...` (helps tell legacy encodings apart), `--locale hu|de|en-US|...` or `--decimal comma` / `--date-order dmy` (European numbers and dates such as `1.234,56` and `16.12.2026`; Hungarian `2026.12.16.` is always read), `--delimiter`, `--header auto|yes|no`, `--null`, `--normalize-width`, `--json`, `--fail-on-invalid`. See `hoppin inspect --help` and `hoppin convert --help`.

Codes with leading zeros (`007`, `0120…`) stay text, so postal codes and product codes are never turned into numbers. Amounts written as `1,234`, `(1,234)`, `▲1,234`, `△1,234` or `¥1,234` are recognized as exact decimals (never floating point). `--type 金額=decimal` fixes a column's type and counts values that do not fit; `--empty-is-text` keeps empty fields as empty strings instead of NULL.

## Web UI (preview)

```sh
hoppin serve --open        # http://localhost:4580/
```

Drop a CSV / TSV file to see how Hoppin reads it: the detected encoding and how sure the guess is, the delimiter, column types, rows set aside, suspected mojibake and the first 200 rows. The encoding and delimiter can be changed on the page. Text in the data is shown with the glyphs of its language (Japanese, Simplified / Traditional Chinese, Korean), and the UI is available in ja / en / zh-Hans / zh-Hant / ko. The server listens on `127.0.0.1` only; files never leave the computer.

On Windows, unzip `hoppin-<version>-windows-x64.zip` from the [GitHub Release](https://github.com/kent-tokyo/hoppin/releases) and double-click `start-hoppin.bat`. It opens the browser, and closing the console window stops Hoppin. `start-hoppin.bat 4581` uses another port.

Developing the UI: see [web/README.md](web/README.md).

## AI clients (MCP)

`hoppin mcp` is a [Model Context Protocol](https://modelcontextprotocol.io/) server on standard input / output, so Claude and other AI clients can inspect files, convert them and plan loads with Hoppin. Claude Desktop (`claude_desktop_config.json`):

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
| `replace_execute`, `db_load_execute` | run the load: only with `--allow-execute` |

Safe by default: tools that change data are not offered unless the server is started with `--allow-execute`; every option is checked against a list per tool (a client cannot add `--execute`); `convert` only writes new files; `--root DIR` keeps every path inside the given folders. Connection settings come only from the environment the client starts the server with (`HOPPIN_DB_URL`, `HOPPIN_SNOWFLAKE_*`, set in its `env`), so passwords stay out of the conversation.

## Repository layout

| Path | Role |
|---|---|
| `crates/hoppin-core` | Shared data model |
| `crates/hoppin-engine` | Execution engine |
| `crates/hoppin-hop` | Apache Hop (`.hpl` / `.hwf`) compatibility |
| `crates/hoppin-excel` | Excel input |
| `crates/hoppin-csv` | CSV / text files |
| `crates/hoppin-encoding` | Multilingual text and encodings |
| `crates/hoppin-snowflake` | Snowflake connector |
| `crates/hoppin-server` | Web UI server and API (Axum, UI embedded) |
| `crates/hoppin-cli` | CLI (`hoppin` package and binary) |
| `crates/hoppin-python` | Python bindings (PyO3) |
| `web/` | Web UI (Svelte 5 + TypeScript) |
| `packaging/windows/` | `start-hoppin.bat` and the Windows zip readme |
| `benchmarks/` | Performance comparison with Apache Hop |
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
