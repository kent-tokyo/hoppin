//! Running a [`Plan`] on a database session.
//!
//! Safety rules enforced here, the same for every database:
//!
//! * every `ExpectZero` check must return 0, or the run stops;
//! * the stage total of each sum column must equal the exact total read
//!   from the source (amounts such as `1,234` or `▲5` in a sum column are
//!   loaded as plain numbers, and anything else there is an error);
//! * rejected source rows stop the run before the target is touched
//!   (unless allowed with [`RunOptions::max_rejected`]);
//! * once the transaction is open, any failure is followed by `ROLLBACK`,
//!   so the target keeps its previous rows;
//! * a failed run is recorded in the load history (best effort).

use std::fmt;
use std::future::{Future, poll_fn};
use std::pin::pin;
use std::task::Poll;

use super::change::{Comparison, enforce};
use super::{Dialect, Plan, Step};
use crate::data::{DataError, Item, RecordSource, Value};
use crate::number::{DecimalTotal, parse_number};

/// A database connection that runs statements in order.
///
/// All statements of one plan run on the same session, so the temporary
/// stage table and the transaction are shared.
#[allow(async_fn_in_trait)]
pub trait Session {
    fn dialect(&self) -> Dialect;
    /// Run a statement and ignore its result.
    async fn execute(&mut self, sql: &str) -> Result<(), String>;
    /// Run a query returning one integer in its first row and column.
    async fn query_i64(&mut self, sql: &str) -> Result<i64, String>;
    /// Insert rows into `table` (already quoted). `columns` are unquoted
    /// names, in the order of each row's values.
    async fn insert_rows(
        &mut self,
        table: &str,
        columns: &[String],
        rows: &[Vec<Value>],
    ) -> Result<(), String>;
    /// Rows per [`Session::insert_rows`] call when the session loads in
    /// bulk (PostgreSQL `COPY`, large MySQL inserts); `None` uses
    /// [`RunOptions`].
    fn bulk_batch_rows(&self, _columns: usize) -> Option<usize> {
        None
    }
}

/// Options for [`run_plan`].
#[derive(Debug, Clone, Copy)]
pub struct RunOptions {
    /// Most rows per insert batch.
    pub batch_rows: usize,
    /// Most values per insert batch (rows × columns).
    pub batch_values: usize,
    /// Rejected source rows allowed before the run stops.
    pub max_rejected: u64,
}

impl Default for RunOptions {
    fn default() -> Self {
        RunOptions {
            batch_rows: 1_000,
            batch_values: 30_000,
            max_rejected: 0,
        }
    }
}

/// Result of a successful run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunReport {
    /// Rows loaded into the stage table (and so into the target).
    pub rows: u64,
    /// Source rows rejected (counted, not loaded).
    pub rejected: u64,
    /// Steps executed.
    pub steps: usize,
    /// Each period compared with the rows the target held before
    /// (`--max-change`), empty without it.
    pub comparisons: Vec<Comparison>,
}

/// Why a run failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunErrorKind {
    /// A safety check returned a non-zero value.
    Check { reason: String, value: i64 },
    /// The database rejected a statement.
    Sql(String),
    /// Reading the source failed.
    Source(String),
    /// The source lacks a column or has more rejected rows than allowed.
    BadSource(String),
    /// The new rows differ from the existing ones by more than
    /// `--max-change` (the message lists the periods).
    TooMuchChange(String),
}

/// A duplicate key rejected by the stage table: MySQL and MariaDB stages are
/// made with `CREATE TEMPORARY TABLE … LIKE`, which copies the primary key.
fn stage_duplicate(e: &str) -> bool {
    e.contains("1062") && e.contains("hoppin_stage_")
}

/// A failed run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunError {
    pub dialect: Dialect,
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
            RunErrorKind::Sql(e) if stage_duplicate(e) => write!(
                f,
                "the source has the same key more than once (the stage table copies the \
                 target's primary key, so {} rejected the second row); remove the duplicates \
                 (for example with a unique step) so each row changes one target row \
                 ({} error: {e})",
                self.dialect, self.dialect
            )?,
            RunErrorKind::Sql(e) => write!(f, "{} error: {e}", self.dialect)?,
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

/// Run the queries of one comparison.
async fn compare<S: Session>(
    session: &mut S,
    check: &super::ChangeCheck,
) -> Result<Comparison, RunErrorKind> {
    let old = session
        .query_i64(&check.old_sql)
        .await
        .map_err(RunErrorKind::Sql)?;
    let new = session
        .query_i64(&check.new_sql)
        .await
        .map_err(RunErrorKind::Sql)?;
    let change = match &check.change_sql {
        Some(sql) => Some(session.query_i64(sql).await.map_err(RunErrorKind::Sql)?),
        None => None,
    };
    Ok(Comparison::new(check, old, new, change))
}

/// `--skip-unchanged`: whether the newest successful load into the target
/// replaced the same months from files with the same contents. Always
/// `false` for plans without file hashes.
pub async fn is_unchanged<S: Session>(session: &mut S, plan: &Plan) -> Result<bool, String> {
    let Some(check) = &plan.unchanged_check else {
        return Ok(false);
    };
    session.execute(&plan.history_ddl).await?;
    Ok(session.query_i64(check).await? > 0)
}

/// Run `plan` on `session`, loading the stage from `source`.
///
/// On failure the open transaction is rolled back and the failure is
/// recorded in the load history before the error is returned.
pub async fn run_plan<S: Session>(
    session: &mut S,
    plan: &Plan,
    source: &mut dyn RecordSource,
    options: RunOptions,
) -> Result<RunReport, RunError> {
    let mut in_tx = false;
    // Exact totals of the sum columns, computed while loading the stage.
    let mut totals: Vec<(String, DecimalTotal)> = Vec::new();
    for step in &plan.steps {
        if let Step::ExpectSourceTotal { column, .. } = step
            && !totals.iter().any(|(c, _)| c == column)
        {
            totals.push((column.clone(), DecimalTotal::new()));
        }
    }
    let mut report = RunReport {
        rows: 0,
        rejected: 0,
        steps: 0,
        comparisons: Vec::new(),
    };
    for (i, step) in plan.steps.iter().enumerate() {
        let result = match step {
            Step::Sql(sql) => session.execute(sql).await.map_err(RunErrorKind::Sql),
            Step::FirstThatWorks(sqls) => {
                for sql in sqls {
                    if session.execute(sql).await.is_ok() {
                        break;
                    }
                }
                Ok(())
            }
            Step::SqlWithRows(sql) => session
                .execute(&format!("{sql}{}{}", report.rows, plan.dialect.from_dual()))
                .await
                .map_err(RunErrorKind::Sql),
            Step::Begin(sql) => {
                let r = session.execute(sql).await.map_err(RunErrorKind::Sql);
                in_tx = r.is_ok();
                r
            }
            Step::Commit => {
                let r = session.execute("COMMIT").await.map_err(RunErrorKind::Sql);
                if r.is_ok() {
                    in_tx = false;
                }
                r
            }
            Step::ExpectZero { sql, reason } => match session.query_i64(sql).await {
                Ok(0) => Ok(()),
                Ok(value) => Err(RunErrorKind::Check {
                    reason: reason.clone(),
                    value,
                }),
                Err(e) => Err(RunErrorKind::Sql(e)),
            },
            Step::LoadStage { stage, columns } => {
                load_stage(
                    session,
                    stage,
                    columns,
                    source,
                    options,
                    &mut totals,
                    &mut report,
                )
                .await
            }
            Step::ExpectSourceTotal {
                column,
                sum_sql,
                reason,
            } => {
                let expected = totals
                    .iter()
                    .find(|(c, _)| c == column)
                    .and_then(|(_, t)| t.total());
                let sql = plan.dialect.zero_if_equal(
                    &format!("({sum_sql})"),
                    expected.as_deref().unwrap_or("NULL"),
                );
                match session.query_i64(&sql).await {
                    Ok(0) => Ok(()),
                    Ok(value) => Err(RunErrorKind::Check {
                        reason: format!(
                            "{reason} (source total {})",
                            expected.as_deref().unwrap_or("NULL")
                        ),
                        value,
                    }),
                    Err(e) => Err(RunErrorKind::Sql(e)),
                }
            }
            Step::CompareExisting(check) => compare(session, check)
                .await
                .map(|c| report.comparisons.push(c)),
            Step::EnforceMaxChange { max_percent } => {
                enforce(&report.comparisons, *max_percent).map_err(RunErrorKind::TooMuchChange)
            }
        };
        report.steps += 1;
        if let Err(kind) = result {
            let mut err = RunError {
                dialect: plan.dialect,
                kind,
                step: i,
                rolled_back: false,
                rollback_error: None,
            };
            if in_tx {
                match session.execute(plan.dialect.rollback()).await {
                    Ok(()) => err.rolled_back = true,
                    // SQLite has already rolled back after some errors, such as a
                    // full disk.
                    Err(e) if e.to_string().contains("no transaction is active") => {}
                    Err(e) => err.rollback_error = Some(e),
                }
            }
            // Best effort: the history table may not exist if creating it failed.
            let _ = session
                .execute(&plan.failure_record.sql(&err.to_string()))
                .await;
            return Err(err);
        }
    }
    Ok(report)
}

async fn load_stage<S: Session>(
    session: &mut S,
    stage: &str,
    columns: &[String],
    source: &mut dyn RecordSource,
    options: RunOptions,
    totals: &mut [(String, DecimalTotal)],
    report: &mut RunReport,
) -> Result<(), RunErrorKind> {
    let schema = source.schema().clone();
    let index: Vec<usize> = columns
        .iter()
        .map(|c| {
            schema.index_of(c).ok_or_else(|| {
                RunErrorKind::BadSource(format!(
                    "column {c:?} is not in {} (columns: {})",
                    source.name(),
                    schema.names().collect::<Vec<_>>().join(", ")
                ))
            })
        })
        .collect::<Result<_, _>>()?;
    // Position in `columns` of each sum column, with its total.
    let sums: Vec<(usize, usize)> = totals
        .iter()
        .enumerate()
        .filter_map(|(t, (c, _))| columns.iter().position(|x| x == c).map(|i| (i, t)))
        .collect();
    let per_batch = session
        .bulk_batch_rows(columns.len())
        .unwrap_or_else(|| {
            options
                .batch_rows
                .min(options.batch_values / columns.len().max(1))
        })
        .max(1);
    // Reads rows until the batch is full; `true` at the end of the source.
    let mut fill = |batch: &mut Vec<Vec<Value>>, report: &mut RunReport| {
        while batch.len() < per_batch {
            let item = source
                .next_item()
                .map_err(|e: DataError| RunErrorKind::Source(e.to_string()))?;
            let done = item.is_none();
            match item {
                Some(Item::Row(row)) => {
                    let mut values: Vec<Value> = index
                        .iter()
                        .map(|&i| row.values.get(i).cloned().unwrap_or(Value::Null))
                        .collect();
                    for &(i, t) in &sums {
                        let (column, total) = &mut totals[t];
                        let bad = |why: String| {
                            RunErrorKind::BadSource(format!(
                                "{}, row {}, column {column}: {why}",
                                source.name(),
                                row.row
                            ))
                        };
                        let plain = match &values[i] {
                            Value::Null => continue,
                            Value::Int(n) => n.to_string(),
                            Value::Decimal(d) => d.clone(),
                            Value::Float(f) if f.is_finite() => parse_number(&f.to_string())
                                .ok_or_else(|| bad(format!("{f} is not a decimal number")))?,
                            Value::Text(t) => {
                                let n = parse_number(t).ok_or_else(|| {
                                    bad(format!("{t:?} is not a number, so it cannot be totalled"))
                                })?;
                                // Load the number, not the formatted text.
                                values[i] = Value::Decimal(n.clone());
                                n
                            }
                            other => {
                                return Err(bad(format!(
                                    "{other} is not a number, so it cannot be totalled"
                                )));
                            }
                        };
                        total.add(&plain).map_err(bad)?;
                    }
                    batch.push(values);
                }
                Some(Item::Rejected(r)) => {
                    report.rejected += 1;
                    if report.rejected > options.max_rejected {
                        return Err(RunErrorKind::BadSource(format!(
                            "rejected row at {}: {}",
                            r.location, r.reason
                        )));
                    }
                }
                None => {}
            }
            if done {
                return Ok(true);
            }
        }
        Ok::<bool, RunErrorKind>(false)
    };
    let mut batch: Vec<Vec<Value>> = Vec::with_capacity(per_batch);
    let mut next: Vec<Vec<Value>> = Vec::with_capacity(per_batch);
    let mut done = fill(&mut batch, report)?;
    while !batch.is_empty() {
        // The insert is started, then the next batch is read while the
        // database works on this one.
        let rejected = report.rejected;
        let (inserted, filled) = {
            let mut insert = pin!(session.insert_rows(stage, columns, &batch));
            let started = poll_fn(|cx| Poll::Ready(insert.as_mut().poll(cx))).await;
            let filled = if done {
                Ok(true)
            } else {
                fill(&mut next, report)
            };
            let inserted = match started {
                Poll::Ready(result) => result,
                Poll::Pending => insert.await,
            };
            (inserted, filled)
        };
        if let Err(e) = inserted {
            // As if the rows after this batch had not been read.
            report.rejected = rejected;
            return Err(RunErrorKind::Sql(e));
        }
        report.rows += batch.len() as u64;
        done = filled?;
        batch.clear();
        std::mem::swap(&mut batch, &mut next);
    }
    Ok(())
}

#[cfg(test)]
#[path = "../../tests/unit/sql_run_tests.rs"]
mod tests;
