# Hoppin

Apache Hop から乗り換えられる、軽量・高速・多言語対応の Rust 製 ETL ツール。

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
| `crates/hoppin-cli` | CLI (`hoppin` binary) |
| `crates/hoppin-python` | Python bindings (PyO3) |
| `web/` | Web UI (Svelte 5 + TypeScript) |
| `benchmarks/` | Performance comparison with Apache Hop |
| `fixtures/` | Hop compatibility fixtures |
| `docs/` | Specs and plans ([roadmap](docs/roadmap.ja.md)) |
| `context.md` | Status, design decisions, open issues |

## Build

```sh
cargo build --workspace
cargo test --workspace
cargo run -p hoppin-cli -- --version
```

## License

Apache License 2.0. See [LICENSE](LICENSE).
