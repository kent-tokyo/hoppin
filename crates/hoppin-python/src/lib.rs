//! Python bindings (PyO3 + maturin), imported as `hoppin._hoppin`.
//!
//! The binding code is behind the `python` feature, which maturin turns on
//! (see `pyproject.toml`): a plain `cargo build --workspace` or `cargo test
//! --workspace` does not need a Python installation.

#[cfg(feature = "python")]
mod py;
#[cfg(feature = "python")]
mod stream;

// Rows can be allocated and freed on different threads: see the `hoppin`
// command's main.rs.
#[cfg(feature = "python")]
#[global_allocator]
static GLOBAL: stoolap_jemalloc::Jemalloc = stoolap_jemalloc::Jemalloc::new();
