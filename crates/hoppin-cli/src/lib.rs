#![doc = include_str!("../README.md")]

mod api;

pub use api::*;

/// Hoppin's version, as `hoppin --version` prints it.
pub const VERSION: &str = hoppin_core::VERSION;
