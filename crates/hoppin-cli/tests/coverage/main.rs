//! Tests added to cover more of the crate, built as one binary so that
//! CI links it once.

mod hop_arguments;
#[cfg(target_os = "linux")]
mod mcp_reviewed_load;
#[cfg(target_os = "linux")]
mod service_dry_run;
