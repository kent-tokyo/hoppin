# Using Hoppin from Rust

English | [Japanese](rust.ja.md)

The `hoppin` crate is the command line tool and a library. The library runs
the same definition files as `hoppin run` and gives the readers behind them.

## Add the dependency

```toml
[dependencies]
hoppin = { version = "0.8", default-features = false, features = ["pipeline"] }
```

Without `default-features = false`, the build also contains what only the
command needs, such as the web UI. `cargo install hoppin` uses the defaults.

| Feature | Modules |
| --- | --- |
| `pipeline` | `hoppin::pipeline`, `hoppin::workflow` |
| `csv` | `hoppin::csv` |
| `excel` | `hoppin::excel` |
| `db` | `hoppin::db` |
| `hop` (includes `pipeline`) | `hoppin::hop` |
| `full` | All of the above |
| `ldap`, `mongodb` | Add these connectors to pipelines |

`hoppin::data` (values, columns and rows) is always there. `pipeline` contains
every reader and connector a definition can name, so it is much larger than
`csv` or `excel` alone. `csv` and `excel` are pure Rust, with everything they
depend on. `pipeline`, `db` and `hop` need a C compiler to build: see
[what is not pure Rust](native-code.md).

## Run a pipeline

```rust
use hoppin::pipeline::{Pipeline, RunOptions};

let pipeline = Pipeline::open("sales.hoppin.toml")?;
let report = pipeline.run(&RunOptions::new().param("YM", "202611"))?;
if report.rows_rejected > 0 {
    for r in &report.rejects {
        eprintln!("{}: {}", r.location, r.reason);
    }
}
```

- Rejected rows do not make a run fail. Check `rows_rejected`, or set
  `RunOptions::fail_on_rejected(true)` to write nothing in that case.
- `Pipeline::collect("step", &options)` returns the rows of an output step
  instead of writing them. Other output steps still write.
- `Pipeline::check` opens the inputs and returns each step's columns.
- `Pipeline::parse` reads a definition from text. Incremental inputs need
  `Pipeline::open`, because their checkpoint is kept next to the file.
- A run blocks. From asynchronous code, call it in
  `tokio::task::spawn_blocking`.

Definitions are described in [Pipeline definitions](pipelines.md). A
[workflow](workflows.md) runs the same way with `hoppin::workflow::Workflow`;
look at `succeeded` in its report.

## Import from Apache Hop

```rust
let imported = hoppin::hop::import("sales.hpl", &[])?;
std::fs::write("sales.hoppin.toml", imported.definition.to_toml())?;
```

`imported.notes` lists what behaves differently. `hoppin::hop::analyze` reports
on a whole project.

## What stays compatible

See [Compatibility and upgrades](compatibility.md). The `hoppin-*` crates that
`hoppin` is built from are published because it needs them. Their APIs can
change in any minor release.
