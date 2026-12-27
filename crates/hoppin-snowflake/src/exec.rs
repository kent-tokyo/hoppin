//! Running a [`ReplacePlan`] against a database session.
//!
//! The executor is independent of the Snowflake driver: anything that can run
//! a statement, run a statement with bound text values, and read one integer
//! implements [`Executor`]. [`crate::connect`] provides the Snowflake one.
//!
//! Safety rules enforced here:
//!
//! * every `ExpectZero` check must return 0, or the run stops;
//! * once `BEGIN TRANSACTION` has run, any failure is followed by `ROLLBACK`,
//!   so the target keeps its previous rows;
//! * a failed run is recorded in the load history (best effort, after the
//!   rollback).

use std::fmt;
use std::io::Write;
use std::path::Path;

use crate::replace::{ReplacePlan, Step};
use hoppin_core::number::{DecimalTotal, parse_number};
use hoppin_core::sql::{ChangeCheck, Comparison, enforce_max_change};

mod stage_writer;
mod staged;
#[cfg(test)]
use stage_writer::STAGE_CHUNK_BYTES;
use stage_writer::{StageWriter, csv_line};
pub use staged::{insert_sql, load_rows_staged};
use staged::{load_stage, load_stage_copy};

/// Error from the database or the driver.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExecError(pub String);

impl fmt::Display for ExecError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ExecError {}

/// A database session that runs statements in order.
///
/// All statements of one plan must run on the same session, so that the
/// temporary stage table and the transaction are shared.
#[allow(async_fn_in_trait)]
pub trait Executor {
    /// Run a statement and ignore its result.
    async fn execute(&mut self, sql: &str) -> Result<(), ExecError>;
    /// Run a statement with `?` placeholders bound to text values (`None` = NULL).
    async fn execute_bound(
        &mut self,
        sql: &str,
        binds: Vec<Option<String>>,
    ) -> Result<(), ExecError>;
    /// Run a query that returns one integer in its first row and column.
    async fn query_i64(&mut self, sql: &str) -> Result<i64, ExecError>;
    /// Run a query and return the text of each row's first column.
    /// `None` when this executor cannot return rows (test mocks).
    async fn query_strings(&mut self, sql: &str) -> Result<Option<Vec<String>>, ExecError> {
        let _ = sql;
        Ok(None)
    }
}

/// Accumulated client-observed database call times by statement category.
/// These durations include network and server waits and can overlap other work.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct SqlTimings {
    pub copy_ns: u128,
    pub query_ns: u128,
    pub statement_ns: u128,
    pub calls: u64,
}

/// Executor wrapper that times calls without recording SQL or bound values.
pub struct TimedExecutor<E> {
    pub inner: E,
    pub timings: SqlTimings,
}

impl<E> TimedExecutor<E> {
    pub fn new(inner: E) -> Self {
        Self {
            inner,
            timings: SqlTimings::default(),
        }
    }
}

impl<E: Executor> Executor for TimedExecutor<E> {
    async fn execute(&mut self, sql: &str) -> Result<(), ExecError> {
        let started = std::time::Instant::now();
        let result = self.inner.execute(sql).await;
        let elapsed = started.elapsed().as_nanos();
        self.timings.calls += 1;
        if sql
            .trim_start()
            .to_ascii_uppercase()
            .starts_with("COPY INTO ")
        {
            self.timings.copy_ns += elapsed;
        } else {
            self.timings.statement_ns += elapsed;
        }
        result
    }
    async fn execute_bound(
        &mut self,
        sql: &str,
        binds: Vec<Option<String>>,
    ) -> Result<(), ExecError> {
        let started = std::time::Instant::now();
        let result = self.inner.execute_bound(sql, binds).await;
        self.timings.calls += 1;
        self.timings.statement_ns += started.elapsed().as_nanos();
        result
    }
    async fn query_i64(&mut self, sql: &str) -> Result<i64, ExecError> {
        let started = std::time::Instant::now();
        let result = self.inner.query_i64(sql).await;
        self.timings.calls += 1;
        self.timings.query_ns += started.elapsed().as_nanos();
        result
    }
    async fn query_strings(&mut self, sql: &str) -> Result<Option<Vec<String>>, ExecError> {
        let started = std::time::Instant::now();
        let result = self.inner.query_strings(sql).await;
        self.timings.calls += 1;
        self.timings.query_ns += started.elapsed().as_nanos();
        result
    }
}

/// The SQL that lists `table`'s columns (`DB.SCHEMA.TABLE`, `SCHEMA.TABLE`
/// or `TABLE`), names compared exactly as `quote_name` writes them.
pub fn columns_query(table: &str) -> String {
    use crate::replace::{quote_ident, quote_str};
    let parts: Vec<&str> = table.split('.').collect();
    let (db, schema, name) = match parts.as_slice() {
        [d, s, t] => (Some(*d), Some(*s), *t),
        [s, t] => (None, Some(*s), *t),
        _ => (None, None, table),
    };
    format!(
        "SELECT COLUMN_NAME FROM {}INFORMATION_SCHEMA.COLUMNS WHERE TABLE_SCHEMA = {} \
         AND TABLE_NAME = {} ORDER BY ORDINAL_POSITION",
        db.map_or(String::new(), |d| format!("{}.", quote_ident(d))),
        schema.map_or("CURRENT_SCHEMA()".to_string(), quote_str),
        quote_str(name)
    )
}

/// Check the plan's columns against the target table before loading:
/// Snowflake names are case-sensitive when quoted, so `sales_no` does not
/// find a column created as `SALES_NO`. Skipped when the table's columns
/// cannot be listed.
pub async fn check_target_columns<E: Executor>(
    exec: &mut E,
    table: &str,
    columns: &[String],
) -> Result<(), String> {
    let Ok(Some(actual)) = exec.query_strings(&columns_query(table)).await else {
        return Ok(());
    };
    if actual.is_empty() {
        return Err(format!(
            "table {table} not found (or no access to it). Names are case-sensitive: \
             a table created without quotes has an upper-case name"
        ));
    }
    hoppin_core::sql::check_columns(table, columns, &actual, true)
}

/// Rows to load into the stage table, as text (Snowflake casts on insert).
pub trait RowSource {
    /// Column names, in the order of each row's values.
    fn columns(&self) -> &[String];
    /// The next row, or `None` at the end.
    fn next_row(&mut self) -> Result<Option<Vec<Option<String>>>, String>;
    /// Content hash of each source file (`sha256:…`, in file order), when
    /// computed while reading. Asked after the last row.
    fn source_hashes(&self) -> Option<Vec<String>> {
        None
    }
}

/// A [`RowSource`] over rows already in memory.
#[derive(Debug, Clone, Default)]
pub struct VecSource {
    columns: Vec<String>,
    rows: std::vec::IntoIter<Vec<Option<String>>>,
}

impl VecSource {
    pub fn new(columns: Vec<String>, rows: Vec<Vec<Option<String>>>) -> VecSource {
        VecSource {
            columns,
            rows: rows.into_iter(),
        }
    }
}

impl RowSource for VecSource {
    fn columns(&self) -> &[String] {
        &self.columns
    }
    fn next_row(&mut self) -> Result<Option<Vec<Option<String>>>, String> {
        Ok(self.rows.next())
    }
}

/// Files in an external stage that `COPY INTO` loads the stage table from,
/// instead of `INSERT` statements: the rows are written as gzip CSV files,
/// uploaded, copied in with one statement per 1,000 files and deleted again
/// (kept when the copy fails).
pub trait StageFiles {
    /// Where the files go, as SQL names it, ending in `/`
    /// (`@SALES.PUBLIC.HOPPIN_STAGE/hoppin-load-1a2b/`).
    fn location(&self) -> &str;
    /// Put the local file `path` into the stage folder as `name`.
    fn upload(&mut self, name: &str, path: &Path) -> Result<(), String>;
    /// Wait for any uploads scheduled by `upload`.
    fn finish_uploads(&mut self) -> Result<(), String> {
        Ok(())
    }
    /// Record cumulative gzip worker time, excluding waiting for input.
    fn record_compression_ns(&mut self, _ns: u128) {}
    /// Delete the uploaded files (after the copy, or after a failure).
    fn remove(&mut self, names: &[String]) -> Result<(), String>;
}

/// How `COPY INTO` reads the files [`load_stage_copy`] writes: every value
/// is quoted (`""` inside), so an unquoted empty field is NULL and `""` is
/// an empty string; nothing else is escaped or trimmed.
pub const COPY_FILE_FORMAT: &str = "FILE_FORMAT = (TYPE = CSV FIELD_DELIMITER = ',' \
     RECORD_DELIMITER = '\\n' FIELD_OPTIONALLY_ENCLOSED_BY = '\"' ESCAPE = NONE \
     ESCAPE_UNENCLOSED_FIELD = NONE EMPTY_FIELD_AS_NULL = TRUE NULL_IF = () \
     TRIM_SPACE = FALSE ERROR_ON_COLUMN_COUNT_MISMATCH = TRUE COMPRESSION = GZIP \
     ENCODING = 'UTF8')";

/// Snowflake's limit on file names in one `COPY INTO … FILES = (…)`.
const COPY_MAX_FILES: usize = 1000;

/// Snowflake's limit on rows in one `VALUES` list.
pub const MAX_VALUES_ROWS: usize = 16_384;

/// Options for [`run_plan`].
#[derive(Debug, Clone, Copy)]
pub struct RunOptions {
    /// Most rows per `INSERT` into the stage table (Snowflake allows at
    /// most 16,384 rows in one `VALUES` list).
    pub batch_rows: usize,
    /// Most bound values per `INSERT` (rows × columns). This usually decides
    /// the batch size: 8 columns → 2,000 rows, 50 columns → 320 rows.
    pub batch_values: usize,
    /// Rows per file when loading through an external stage.
    pub file_rows: usize,
}

impl Default for RunOptions {
    fn default() -> Self {
        RunOptions {
            batch_rows: MAX_VALUES_ROWS,
            batch_values: 16_000,
            file_rows: 500_000,
        }
    }
}

/// Result of a successful run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunReport {
    /// Rows loaded into the stage table (and so into the target).
    pub rows: u64,
    /// Statements and checks executed.
    pub steps: usize,
    /// Each month compared with the rows the target held before
    /// (`--max-change`), empty without it.
    pub comparisons: Vec<Comparison>,
}

/// Why a run failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunErrorKind {
    /// A safety check returned a non-zero value.
    Check { reason: String, value: i64 },
    /// The new rows differ from the existing ones by more than
    /// `--max-change` (the message lists the periods).
    TooMuchChange(String),
    /// The database rejected a statement.
    Sql(String),
    /// Reading the source rows failed.
    Source(String),
    /// The source has no columns or a row of the wrong width.
    BadSource(String),
}

/// A failed run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunError {
    pub kind: RunErrorKind,
    /// Index of the failing step in the plan.
    pub step: usize,
    /// Whether the transaction was open and has been rolled back.
    pub rolled_back: bool,
    /// Rollback failure, if the rollback itself failed.
    pub rollback_error: Option<String>,
}

impl fmt::Display for RunError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.kind {
            RunErrorKind::Check { reason, value } => {
                write!(f, "check failed: {reason} (returned {value})")?
            }
            RunErrorKind::Sql(e) => write!(f, "Snowflake error: {e}")?,
            RunErrorKind::Source(e) => write!(f, "reading the source failed: {e}")?,
            RunErrorKind::BadSource(e) => write!(f, "bad source data: {e}")?,
            RunErrorKind::TooMuchChange(e) => f.write_str(e.trim_end())?,
        }
        if let RunErrorKind::TooMuchChange(_) = &self.kind
            && !self.rolled_back
        {
            // The message already says that nothing was changed.
            return Ok(());
        }
        if self.rolled_back {
            f.write_str("; changes were rolled back")?;
        } else {
            f.write_str("; the target table was not changed")?;
        }
        if let Some(e) = &self.rollback_error {
            write!(f, " (ROLLBACK failed: {e})")?;
        }
        Ok(())
    }
}

impl std::error::Error for RunError {}

/// Whether the target already holds exactly this load: the newest successful
/// load into the target replaced the same periods from files with the same
/// content hashes. Creates the history table if it is missing. Nothing else
/// is changed.
pub async fn is_unchanged<E: Executor>(
    exec: &mut E,
    plan: &ReplacePlan,
) -> Result<bool, ExecError> {
    let Some(check) = &plan.unchanged_check else {
        return Ok(false);
    };
    for sql in &plan.history_setup {
        exec.execute(sql).await?;
    }
    Ok(exec.query_i64(check).await? > 0)
}

/// Run every step of `plan` on `exec`, loading `source` into the stage table.
pub async fn run_plan<E: Executor, S: RowSource>(
    exec: &mut E,
    plan: &ReplacePlan,
    source: &mut S,
    options: RunOptions,
) -> Result<RunReport, RunError> {
    run_plan_staged(exec, plan, source, options, None).await
}

/// [`run_plan`], loading the stage table with `COPY INTO` from `files` when
/// given (bulk loads), with `INSERT` statements otherwise.
pub async fn run_plan_staged<E: Executor, S: RowSource>(
    exec: &mut E,
    plan: &ReplacePlan,
    source: &mut S,
    options: RunOptions,
    files: Option<&mut dyn StageFiles>,
) -> Result<RunReport, RunError> {
    run_plan_typed(exec, plan, source, options, files, None).await
}

/// [`run_plan_staged`] with the `DATA_TYPE` of each source column, so that
/// JSON and binary columns are parsed on the way into the stage table.
pub async fn run_plan_typed<E: Executor, S: RowSource>(
    exec: &mut E,
    plan: &ReplacePlan,
    source: &mut S,
    options: RunOptions,
    mut files: Option<&mut dyn StageFiles>,
    types: Option<&[String]>,
) -> Result<RunReport, RunError> {
    let mut in_tx = false;
    let mut rows = 0u64;
    let mut comparisons: Vec<Comparison> = Vec::new();
    // Exact totals of the sum columns, computed while loading the stage.
    let mut totals: Vec<(String, DecimalTotal)> = Vec::new();
    for step in &plan.steps {
        if let Step::ExpectSourceTotal { column, .. } = step
            && !totals.iter().any(|(c, _)| c == column)
        {
            totals.push((column.clone(), DecimalTotal::new()));
        }
    }
    for (i, step) in plan.steps.iter().enumerate() {
        let result: Result<(), RunErrorKind> = match step {
            Step::Sql(sql) => {
                let r = exec.execute(sql).await.map_err(|e| RunErrorKind::Sql(e.0));
                if r.is_ok() {
                    match sql.as_str() {
                        "BEGIN TRANSACTION" => in_tx = true,
                        "COMMIT" | "ROLLBACK" => in_tx = false,
                        _ => {}
                    }
                }
                r
            }
            Step::ExpectZero { sql, reason } => match exec.query_i64(sql).await {
                Ok(0) => Ok(()),
                Ok(value) => Err(RunErrorKind::Check {
                    reason: reason.clone(),
                    value,
                }),
                Err(e) => Err(RunErrorKind::Sql(e.0)),
            },
            Step::ExpectSourceTotal {
                column,
                sum_sql,
                reason,
            } => {
                let expected = totals
                    .iter()
                    .find(|(c, _)| c == column)
                    .and_then(|(_, t)| t.total());
                let literal = expected.as_deref().unwrap_or("NULL");
                let sql = format!("SELECT IFF(EQUAL_NULL(({sum_sql}),\n  {literal}), 0, 1)");
                match exec.query_i64(&sql).await {
                    Ok(0) => Ok(()),
                    Ok(value) => Err(RunErrorKind::Check {
                        reason: format!("{reason} (source total {literal})"),
                        value,
                    }),
                    Err(e) => Err(RunErrorKind::Sql(e.0)),
                }
            }
            Step::CompareExisting(check) => match compare(exec, check).await {
                Ok(c) => {
                    comparisons.push(c);
                    Ok(())
                }
                Err(e) => Err(RunErrorKind::Sql(e.0)),
            },
            Step::EnforceMaxChange { max_percent } => {
                enforce_max_change(&comparisons, *max_percent).map_err(RunErrorKind::TooMuchChange)
            }
            Step::RecordLoad => exec
                .execute(&plan.record.success_sql(source.source_hashes().as_deref()))
                .await
                .map_err(|e| RunErrorKind::Sql(e.0)),
            Step::LoadStage { stage_table } => {
                let loaded = match files.as_deref_mut() {
                    Some(f) => {
                        load_stage_copy(exec, stage_table, source, options, &mut totals, types, f)
                            .await
                    }
                    None => {
                        load_stage(exec, stage_table, source, options, &mut totals, types).await
                    }
                };
                match loaded {
                    Ok(n) => {
                        rows = n;
                        Ok(())
                    }
                    Err(e) => Err(e),
                }
            }
        };
        if let Err(kind) = result {
            let mut err = RunError {
                kind,
                step: i,
                rolled_back: false,
                rollback_error: None,
            };
            if in_tx {
                match exec.execute("ROLLBACK").await {
                    Ok(()) => err.rolled_back = true,
                    Err(e) => err.rollback_error = Some(e.0),
                }
            }
            // Best effort: the failure itself must not be hidden by this.
            let _ = exec
                .execute(
                    &plan
                        .record
                        .failure_sql(&err.to_string(), source.source_hashes().as_deref()),
                )
                .await;
            return Err(err);
        }
    }
    Ok(RunReport {
        rows,
        steps: plan.steps.len(),
        comparisons,
    })
}

/// Run the queries of one comparison.
async fn compare<E: Executor>(exec: &mut E, check: &ChangeCheck) -> Result<Comparison, ExecError> {
    let old = exec.query_i64(&check.old_sql).await?;
    let new = exec.query_i64(&check.new_sql).await?;
    let change = match &check.change_sql {
        Some(sql) => Some(exec.query_i64(sql).await?),
        None => None,
    };
    Ok(Comparison::new(check, old, new, change))
}

/// Positions of the sum columns in the rows, with their index in `totals`.
fn sum_positions(columns: &[String], totals: &[(String, DecimalTotal)]) -> Vec<(usize, usize)> {
    totals
        .iter()
        .enumerate()
        .filter_map(|(t, (c, _))| columns.iter().position(|x| x == c).map(|i| (i, t)))
        .collect()
}

/// Checks a row's width and turns its amounts (`1,234`, `▲5`) into plain
/// numbers, adding them to the exact totals. `n` is the row number.
fn prepare_row(
    row: &mut [Option<String>],
    width: usize,
    n: u64,
    sums: &[(usize, usize)],
    totals: &mut [(String, DecimalTotal)],
) -> Result<(), RunErrorKind> {
    if row.len() != width {
        return Err(RunErrorKind::BadSource(format!(
            "row {n} has {} values, expected {width}",
            row.len()
        )));
    }
    for &(i, t) in sums {
        let (column, sum) = &mut totals[t];
        let Some(text) = &row[i] else { continue };
        let v = parse_number(text).ok_or_else(|| {
            RunErrorKind::BadSource(format!(
                "row {n}, column {column}: {text:?} is not a number, so it cannot be totalled"
            ))
        })?;
        sum.add(&v)
            .map_err(|e| RunErrorKind::BadSource(format!("column {column}: {e}")))?;
        row[i] = Some(v);
    }
    Ok(())
}

/// Validate JSON before casting it to a Snowflake semi-structured type.
/// OBJECT and ARRAY casts return SQL NULL on a mismatch, so an explicit
/// check is required to prevent silent data loss.
pub fn validate_json_value(ty: &str, text: &str) -> Result<(), String> {
    let json: serde_json::Value =
        serde_json::from_str(text).map_err(|e| format!("invalid JSON: {e}"))?;
    if (ty == "OBJECT" && !json.is_object()) || (ty == "ARRAY" && !json.is_array()) {
        return Err(format!("expected JSON {}", ty.to_ascii_lowercase()));
    }
    Ok(())
}

#[cfg(test)]
#[path = "../tests/unit/exec_tests.rs"]
mod tests;
