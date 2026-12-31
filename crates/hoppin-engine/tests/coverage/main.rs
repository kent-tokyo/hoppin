//! Tests added to cover more of the crate, built as one binary so that
//! CI links it once.

mod bolt_stand_in;
mod db_query_sqlite;
mod definition_external_errors;
mod definition_row_errors;
mod definition_wrong_values;
mod dimension_sqlite;
mod expressions;
mod falkordb_stand_in;
mod ftp_stand_in;
mod http_stand_ins;
mod incremental_refusals;
mod input_refusals;
mod legacy_formats;
mod parquet_types;
mod reject_replay;
mod sample_files;
#[cfg(unix)]
mod sftp_stand_in;
mod workflow_data_actions;
mod workflow_file_actions;
mod workflow_parse_errors;
mod write_round_trip;
mod xml_out_run_each;
