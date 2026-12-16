//! Snowflake connector and bulk loader.

pub mod replace;

pub use replace::{PeriodColumn, ReplacePlan, ReplaceTarget, Step, plan_replace};
