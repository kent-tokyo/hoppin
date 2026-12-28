//! Tests added to cover more of the crate, built as one binary so that
//! CI links it once.

mod dynamodb_stand_in;
mod hop_arguments;
#[cfg(target_os = "linux")]
mod mcp_reviewed_load;
mod run_arguments;
mod s3_stand_in;
#[cfg(target_os = "linux")]
mod service_dry_run;
