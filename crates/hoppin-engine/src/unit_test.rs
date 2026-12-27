//! Pipeline unit tests: run a pipeline and compare the rows of chosen steps
//! with expected rows in CSV files (Apache Hop's pipeline unit tests with
//! golden data sets). Input steps can be fed from CSV files instead.
//!
//! ```toml
//! format = 1
//! name = "sales by month"
//! pipeline = "sales.hoppin.toml"
//!
//! [parameters]
//! YM = "202611"
//!
//! [[expect]]
//! step = "by month"
//! file = "expected/by-month.csv"
//! # step column = file column, when they differ
//! columns = { amount = "total" }
//! # compare in this order (both sides are sorted); omit to keep row order
//! order = ["month"]
//! # how values are compared: "typed" (default), "strict" or "compatible"
//! compare = "typed"
//!
//! [[input]]
//! step = "orders"
//! file = "data/orders.csv"
//! ```
//!
//! Paths are relative to the test file. The pipeline runs as usual (its
//! outputs are written) with the rows of each `expect` step captured on
//! the side.

use std::path::{Path, PathBuf};

use toml::{Table, Value};

use crate::definition::{self, HopDef, PipelineDef, Route, StepDef, StepKind};
use crate::runner::RunOptions;

mod execute;
mod file;
mod values;
pub use file::{Compare, DataSet, TestDef, is_test, parse, read, to_toml};

pub use execute::{TestReport, run, run_file};
#[cfg(test)]
use values::decimals;
use values::{json_text, matches, shown};

#[cfg(test)]
use execute::{compare, read_csv};

#[cfg(test)]
#[path = "../tests/unit/unit_test_tests.rs"]
mod tests;
