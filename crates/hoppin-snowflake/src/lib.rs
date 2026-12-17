//! Snowflake connector and bulk loader.

pub mod connect;
pub mod exec;
pub mod replace;

pub use connect::{SnowflakeConfig, SnowflakeSession, connect};
pub use exec::{
    Executor, RowSource, RunError, RunOptions, RunReport, VecSource, check_target_columns,
    columns_query, is_unchanged, run_plan,
};
pub use replace::{LoadMeta, PeriodColumn, ReplacePlan, ReplaceTarget, Step, plan_replace};
