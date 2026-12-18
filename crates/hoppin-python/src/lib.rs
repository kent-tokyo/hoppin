//! Python bindings (PyO3 + maturin), imported as `hoppin._hoppin`.
//!
//! The binding code is behind the `python` feature, which maturin turns on
//! (see `pyproject.toml`): a plain `cargo build --workspace` or `cargo test
//! --workspace` does not need a Python installation.

#[cfg(feature = "python")]
mod py;
#[cfg(feature = "python")]
mod stream;

// Rows are built on the pipeline's threads and freed on Python's; glibc's
// malloc is slow at freeing memory another thread allocated (see the CLI's
// main.rs). mimalloc is not.
#[cfg(feature = "python")]
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;
