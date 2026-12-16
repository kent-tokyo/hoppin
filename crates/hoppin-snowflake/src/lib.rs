//! Snowflake connector and bulk loader.

pub mod replace;

pub use replace::{LoadMeta, PeriodColumn, ReplacePlan, ReplaceTarget, Step, plan_replace};
