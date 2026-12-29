//! Apache Hop (`.hpl` / `.hwf`) compatibility.
//!
//! Phase 0 of the roadmap: read Hop pipelines, workflows and project
//! settings, and report what it takes to run them on Hoppin
//! ([`analyze::analyze`], `hoppin hop analyze`).

pub mod analyze;
pub mod catalog;
pub mod draft;
mod formula;
mod hop_flatten;
#[cfg(test)]
#[path = "../tests/unit/lib_hop_flatten_tests.rs"]
mod hop_flatten_tests;
#[cfg(test)]
#[path = "../tests/unit/lib_hop_group_column_tests.rs"]
mod hop_group_column_tests;
pub mod import;
mod import_std;
pub mod import_test;
pub mod import_wf;
mod import_xml;
pub mod js;
pub mod knime;
pub mod model;
mod number_range;
#[cfg(test)]
#[path = "../tests/unit/lib_number_range_tests.rs"]
mod number_range_tests;
pub mod project;
mod set_value_constant;
#[cfg(test)]
#[path = "../tests/unit/lib_set_value_constant_tests.rs"]
mod set_value_constant_tests;
mod set_value_field;
#[cfg(test)]
#[path = "../tests/unit/lib_set_value_field_tests.rs"]
mod set_value_field_tests;
pub mod talend;
pub mod xml;

pub use analyze::{Report, analyze};
pub use model::HopFile;
pub use project::Project;

#[cfg(test)]
#[path = "../tests/unit/lib_field_splitter_tests.rs"]
mod field_splitter_tests;
#[cfg(test)]
#[path = "../tests/unit/lib_string_cut_tests.rs"]
mod string_cut_tests;

#[cfg(test)]
#[path = "../tests/unit/lib_group_by_all_tests.rs"]
mod group_by_all_tests;

#[cfg(test)]
#[path = "../tests/unit/inject_join_tests.rs"]
mod inject_join_tests;
