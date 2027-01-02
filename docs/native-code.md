# Pure Rust, and what is not

[日本語](native-code.ja.md)

Hoppin is meant to be pure Rust: code that the Rust compiler checks, and that
builds without a C compiler. This page says how far that holds today.

## What is pure Rust

- **Hoppin's own code.** The engine, readers, writers, connectors, server and
  command line are Rust, with no C or C++ of their own. The web UI is
  TypeScript, and the Python package is a thin wrapper of the Rust engine.
- **The CSV and Excel readers, with everything they depend on.** The library
  features `csv` and `excel`, and the crates `hoppin-csv`, `hoppin-excel`,
  `hoppin-encoding` and `hoppin-core`, build without a C compiler and need no
  C library on the system.
- **Most connectors and formats.** The clients for PostgreSQL, MySQL, SQL
  Server, Oracle, Snowflake, Cassandra, Kafka and SFTP, and the readers of
  Parquet, Avro, Arrow and Access files, are Rust. Oracle needs no Instant
  Client. Encrypted connections and zstd use the libraries below.
- **The `javascript` step and memory allocation.** The step runs on
  [quickjs-oxide](https://crates.io/crates/quickjs-oxide), which has no
  `unsafe` code. The command and the Python package allocate memory with
  [stoolap-jemalloc](https://crates.io/crates/stoolap-jemalloc). Both were
  first published in October 2026.

## What still contains C or assembly

The `hoppin` command and the library features `pipeline`, `db` and `hop`
include these through their dependencies. All are built into the binary, so
there is nothing to install, but building from source needs a C compiler.

| Library | Used for | Why it is still there |
| --- | --- | --- |
| AWS-LC (`aws-lc-sys`) | TLS, and signing for S3, Azure and Google Cloud | The SQL Server, Oracle and Snowflake clients build it in. The pure Rust provider, `rustls-rustcrypto`, says not to use it in production |
| SQLite (`libsqlite3-sys`) | SQLite databases, `sql` steps, the server's history | The Rust rewrite, Turso, is not at 1.0 and not fully compatible |
| zstd (`zstd-sys`) | zstd in Parquet, Avro, Arrow and archives | The Rust port is an experimental prerelease whose compressor is still being rewritten |

The [external-udf step](generic-reliability.md#trusted-native-plugin-lifecycle)
can also load a shared library that you provide. Nothing is loaded unless a
pipeline names one.

## Trying the Rust port of zstd

`cargo install hoppin --features rust-zstd` reads and writes zstd with the Rust
port, libzstd-rs-sys, in place of the C library, for every format. Its
developers call it experimental, so the released binaries do not use it. On
x86-64 Linux and macOS it still assembles one file, which needs a C compiler.

## How it is kept this way

`scripts/check_native.py` runs whenever the dependencies change. It fails when
a library that is not in the table builds native code, when one in the table no
longer does, or when the CSV and Excel readers gain any.
