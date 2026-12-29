//! Load plans: period replace ("洗い替え") and append.

use super::Dialect;
use super::change::{ChangeCheck, change_checks};
use crate::fingerprint::LoadFingerprint;
use crate::{Granularity, MonthSet, Period};

mod append;
mod merge;
mod replace;
mod shared;
pub use append::{plan_append, plan_append_direct};

use super::predicate::months_label;
pub use merge::{MergeMode, plan_merge, plan_merge_changed};
pub use replace::plan_replace;
#[cfg(test)]
use shared::stage_table_name;
use shared::{
    Common, HISTORY_COLS, common, engine_check, fingerprint, months_where, source_total_checks,
};
pub use shared::{Plan, table_lock};

/// How the target table records which month a row belongs to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PeriodColumn {
    /// A column holding `YYYYMM` as text or a number (`対象月 = '202611'`).
    YearMonthText(String),
    /// A `DATE` / `TIMESTAMP` / `DATETIME` column (for example `売上日`).
    Date(String),
}

impl PeriodColumn {
    pub fn name(&self) -> &str {
        match self {
            PeriodColumn::YearMonthText(c) | PeriodColumn::Date(c) => c,
        }
    }
}

/// The table a plan loads into.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    /// Target table, optionally qualified (`schema.table`, `db.table`).
    /// Each part is quoted.
    pub table: String,
    /// Columns to load, by name. Source rows must have all of them.
    pub columns: Vec<String>,
    /// Load history table, optionally qualified. Created if missing.
    pub history_table: String,
    /// Numeric columns whose totals must match between the source and the
    /// target after a period replace (for example `金額`). Row counts are
    /// always checked.
    pub sum_columns: Vec<String>,
    /// Period replace: stop before deleting anything when a period's row
    /// count or a sum column's total differs from the rows already in the
    /// target by more than this percentage (`--max-change`). `None`: no
    /// comparison.
    pub max_change: Option<u32>,
}

/// What a load records in the history table.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LoadMeta {
    /// Identifies this run.
    pub load_id: String,
    /// Source files (or queries) loaded.
    pub source_files: Vec<String>,
    /// `sha256:<hex>` of each source file, in the same order (may be empty).
    pub source_hashes: Vec<String>,
    /// Requested months left untouched because no file covered them.
    pub skipped: Vec<Period>,
    /// Requested months with no file whose rows are deleted anyway.
    pub cleared: Vec<Period>,
    /// Settings used to read the files, part of the load fingerprint.
    pub read_options: String,
}

impl LoadMeta {
    pub fn new(load_id: impl Into<String>) -> LoadMeta {
        LoadMeta {
            load_id: load_id.into(),
            ..LoadMeta::default()
        }
    }
}

/// One step of a plan, run in order by [`super::run_plan`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// Run a statement.
    Sql(String),
    /// Run these statements in turn until one works; none working is not an
    /// error. Used to index a stage table, which only affects speed.
    FirstThatWorks(Vec<String>),
    /// Load the source rows into the stage table (`stage` is quoted).
    LoadStage { stage: String, columns: Vec<String> },
    /// Run a `SELECT` returning one number; anything but 0 stops the run
    /// (with `ROLLBACK` if a transaction is open).
    ExpectZero { sql: String, reason: String },
    /// Compare `sum_sql` (a `SUM` over the stage) with the exact total of
    /// `column` that [`super::run_plan`] computed while reading the source;
    /// a difference stops the run. Catches values the database stored
    /// differently from the file (text read as `1`, rounded decimals).
    ExpectSourceTotal {
        column: String,
        sum_sql: String,
        reason: String,
    },
    /// Run this statement text followed by the number of source rows
    /// loaded (for the history row of a direct load).
    SqlWithRows(String),
    /// Open the transaction.
    Begin(String),
    /// Commit the transaction.
    Commit,
    /// Compare one period's rows in the target with the stage
    /// (`--max-change`); the results are collected for [`Step::EnforceMaxChange`].
    CompareExisting(ChangeCheck),
    /// Stop when a comparison differs by more than `max_percent`.
    EnforceMaxChange { max_percent: u32 },
}

/// The history row written when a run fails (after `ROLLBACK`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FailureRecord {
    dialect: Dialect,
    history: String,
    values: String,
}

impl FailureRecord {
    /// `INSERT` for the history table with this run's error message.
    pub fn sql(&self, error: &str) -> String {
        format!(
            "INSERT INTO {} ({HISTORY_COLS}, status, error)\n  VALUES ({}, 0, 'failed', {})",
            self.history,
            self.values,
            self.dialect.quote_str(error)
        )
    }
}

impl Plan {
    /// The plan as an annotated SQL script, for dry runs and review.
    pub fn to_sql_script(&self) -> String {
        let mut out = if self.months.is_empty() && self.deleted.is_empty() {
            format!("-- Hoppin append ({})\n", self.dialect)
        } else {
            format!(
                "-- Hoppin period replace ({}): load {}, delete {}\n",
                self.dialect,
                months_label(&self.months),
                months_label(&self.deleted)
            )
        };
        for step in &self.steps {
            match step {
                Step::Sql(sql) | Step::Begin(sql) => out.push_str(&format!("{sql};\n")),
                Step::Commit => out.push_str("COMMIT;\n"),
                Step::FirstThatWorks(sqls) => {
                    if let Some(sql) = sqls.first() {
                        out.push_str(&format!("-- [optional] index for speed\n{sql};\n"));
                    }
                }
                Step::SqlWithRows(sql) => out.push_str(&format!(
                    "-- [rows] followed by the number of rows loaded\n{sql}<rows>;\n"
                )),
                Step::LoadStage { stage, .. } => out.push_str(&format!(
                    "-- [load] source rows are inserted into {stage} here\n"
                )),
                Step::ExpectZero { sql, reason } => out.push_str(&format!(
                    "-- [check] must return 0, otherwise abort: {reason}\n{sql};\n"
                )),
                Step::ExpectSourceTotal {
                    column,
                    sum_sql,
                    reason,
                } => out.push_str(&format!(
                    "-- [check] must equal the total of {column} computed from the source files, \
                     otherwise abort: {reason}\n{sum_sql};\n"
                )),
                Step::CompareExisting(c) => out.push_str(&format!(
                    "-- [compare] {} {}: rows in the table now vs the new files\n{};\n{};\n",
                    c.period, c.measure, c.old_sql, c.new_sql
                )),
                Step::EnforceMaxChange { max_percent } => out.push_str(&format!(
                    "-- [check] abort if any period above changes by more than {max_percent}%\n"
                )),
            }
        }
        out
    }
}

/// Error building a plan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlanError {
    NoMonths,
    NoColumns,
    /// Days were selected but the period column holds `YYYYMM` months.
    DaysNeedDateColumn(String),
    /// The period column is not among the columns loaded into the target.
    PeriodColumnNotLoaded(String),
    /// A column to reconcile totals for is not among the loaded columns.
    SumColumnNotLoaded(String),
    /// A name with a character the database cannot hold in an identifier.
    BadName(String),
    /// A column listed twice in the columns or the sum columns.
    DuplicateColumn(String),
    /// Source totals are checked on a stage table, which a direct load has not.
    SumColumnNeedsStage(String),
    /// An upsert, update or delete without key columns.
    NoKeys,
    /// A key or update column that is not among the loaded columns.
    KeyNotLoaded(String),
}

impl std::fmt::Display for PlanError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PlanError::NoMonths => f.write_str("no months selected"),
            PlanError::DaysNeedDateColumn(c) => write!(
                f,
                "replacing single days needs a date column (--date-column); \
                 {c:?} holds YYYYMM months"
            ),
            PlanError::NoColumns => f.write_str("no columns to load"),
            PlanError::PeriodColumnNotLoaded(c) => write!(
                f,
                "period column {c:?} is not in the columns to load; add it to the columns"
            ),
            PlanError::SumColumnNotLoaded(c) => write!(
                f,
                "sum column {c:?} is not in the columns to load; add it to the columns"
            ),
            PlanError::BadName(n) => write!(f, "invalid table or column name {n:?}"),
            PlanError::DuplicateColumn(c) => write!(f, "column {c:?} is listed twice"),
            PlanError::NoKeys => f.write_str(
                "no key columns: list the columns that identify a row, for example keys = [\"伝票番号\"]",
            ),
            PlanError::KeyNotLoaded(c) => write!(
                f,
                "column {c:?} is not among the columns loaded into the table"
            ),
            PlanError::SumColumnNeedsStage(c) => write!(
                f,
                "sum column {c:?} needs the staged load (a direct load has no stage to check totals on)"
            ),
        }
    }
}

impl std::error::Error for PlanError {}

#[cfg(test)]
#[path = "../../tests/unit/sql_plan_tests.rs"]
mod tests;
