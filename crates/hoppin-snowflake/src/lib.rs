//! Snowflake connector and bulk loader.

pub mod connect;
pub mod exec;
pub mod replace;
pub mod schema;
pub mod staged_copy;
pub mod values;

pub use connect::{QueryReportError, SnowflakeConfig, SnowflakeSession, connect, is_url};
pub use exec::{
    COPY_FILE_FORMAT, Executor, RowSource, RunError, RunOptions, RunReport, StageFiles, VecSource,
    check_target_columns, columns_query, is_unchanged, run_plan, run_plan_staged, run_plan_typed,
};
pub use replace::{LoadMeta, PeriodColumn, ReplacePlan, ReplaceTarget, Step, plan_replace};
