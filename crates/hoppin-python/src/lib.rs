//! Python bindings (PyO3 + maturin), imported as `hoppin._hoppin`.
//!
//! The binding code is behind the `python` feature, which maturin turns on
//! (see `pyproject.toml`): a plain `cargo build --workspace` or `cargo test
//! --workspace` does not need a Python installation.

#[cfg(feature = "python")]
mod py;
#[cfg(feature = "python")]
mod stream;

// Rows can be allocated and freed on different threads. On macOS use
// mimalloc v2 without malloc overrides: it uses thread-local storage
// instead of the fixed slot used by other mimalloc copies in Python.
#[cfg(feature = "python")]
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;
