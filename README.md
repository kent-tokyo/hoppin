# Hoppin

[![CI](https://github.com/kent-tokyo/hoppin/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/kent-tokyo/hoppin/actions/workflows/ci.yml)
[![codecov](https://codecov.io/gh/kent-tokyo/hoppin/graph/badge.svg)](https://codecov.io/gh/kent-tokyo/hoppin)

English | [日本語](README_ja.md)

**The CJK-first ETL tool.** Hoppin is a lightweight, fast ETL tool written in Rust, built for Chinese, Japanese and Korean business data and designed as a migration target for Apache Hop.

> Hoppin is in early development (0.0.x). The features below are the design goals; see [ROADMAP.md](ROADMAP.md) for what is planned and when.

## Why Hoppin for CJK data

- **Legacy encodings, detected and converted**: Shift_JIS / CP932, EUC-JP, GBK / GB18030, Big5, EUC-KR / CP949 and UTF-8 with or without BOM (planned for 0.1.0).
- **No mojibake, no silent data loss**: every conversion is verified; unmappable characters are reported, never dropped (planned).
- **CJK identifiers in Snowflake**: Japanese / Chinese / Korean table and column names are quoted and kept as-is (SQL generation implemented; execution planned for 0.2.0).
- **Full-width / half-width normalization**: optional normalization of digits, letters and katakana (planned).
- **Japanese era dates**: parse dates such as 令和8年11月 (planned).
- **UI in Japanese, English, Simplified Chinese, Traditional Chinese and Korean** (planned for 0.4.0).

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
| `crates/hoppin-server` | Web API (Axum) |
| `crates/hoppin-cli` | CLI (`hoppin` package and binary) |
| `crates/hoppin-python` | Python bindings (PyO3) |
| `web/` | Web UI (Svelte 5 + TypeScript) |
| `benchmarks/` | Performance comparison with Apache Hop |
| `fixtures/` | Hop compatibility fixtures |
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
