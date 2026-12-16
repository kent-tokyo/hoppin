# Hoppin

English | [日本語](README_ja.md)

A lightweight, fast, multilingual ETL tool written in Rust, designed as a migration target for Apache Hop.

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
