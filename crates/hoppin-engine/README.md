# hoppin-engine

The Rust ETL engine of [Hoppin](https://crates.io/crates/hoppin): run data pipelines and workflows from your own code.

- Connect record sources, row transforms, and sinks using Hoppin's shared data model.
- Build data pipelines from TOML definitions with filters, joins, lookups, aggregates, and pivots, and orchestrate runs with workflow actions and retries.
- Collect run statistics and rejected rows for inspection.

[Rust API documentation](https://docs.rs/hoppin-engine) · [Pipeline configuration guide](https://github.com/kent-tokyo/hoppin/blob/main/docs/pipelines.md) · [Recoverable database runs](https://github.com/kent-tokyo/hoppin/blob/main/docs/recoverable-runs.md) · [Hoppin CLI](https://crates.io/crates/hoppin)
