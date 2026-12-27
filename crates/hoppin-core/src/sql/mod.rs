//! SQL generation shared by every database connector.
//!
//! [`Dialect`] knows how each database quotes names and strings and spells
//! the few statements that differ (temporary tables, transactions, month
//! expressions). [`plan_replace`] and [`plan_append`] build load plans that
//! any connector runs with [`run_plan`] through its [`Session`].
//!
//! The plans are the same on every database:
//!
//! 1. Create the load history table if it is missing.
//! 2. Create a temporary stage table shaped like the target and load the
//!    source rows into it.
//! 3. Check the stage before touching the target, including that each sum
//!    column's total equals the exact total read from the source. With
//!    `max_change`, compare each period with the rows already in the target
//!    and stop when they differ by more than that percentage.
//! 4. In one transaction: delete the selected months (period replace only),
//!    insert from the stage, reconcile row counts and totals, record the
//!    load in the history table, then commit.

mod change;
mod coerce;
mod dialect;
mod names;
mod plan;
mod predicate;
mod run;

pub use change::{
    ChangeCheck, Comparison, Measure, NO_BASE, change_checks, enforce as enforce_max_change,
    format_comparisons, thousands,
};
pub use coerce::{ColumnType, canonical, check_binary_float, coerce, has_offset};
pub use dialect::{Dialect, ORACLE_BEGIN};
pub use names::check_columns;
pub use plan::{
    FailureRecord, LoadMeta, MergeMode, PeriodColumn, Plan, PlanError, Step, Target, plan_append,
    plan_append_direct, plan_merge, plan_merge_changed, plan_replace, table_lock,
};
pub use predicate::{months_label, months_predicate};
pub use run::{RunError, RunErrorKind, RunOptions, RunReport, Session, is_unchanged, run_plan};
