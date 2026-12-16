//! Running a [`Plan`] on a database session.
//!
//! Safety rules enforced here, the same for every database:
//!
//! * every `ExpectZero` check must return 0, or the run stops;
//! * rejected source rows stop the run before the target is touched
//!   (unless allowed with [`RunOptions::max_rejected`]);
//! * once the transaction is open, any failure is followed by `ROLLBACK`,
//!   so the target keeps its previous rows;
//! * a failed run is recorded in the load history (best effort).

use std::fmt;

use super::{Dialect, Plan, Step};
use crate::data::{DataError, Item, RecordSource, Value};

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
            RunErrorKind::Sql(e) => write!(f, "{} error: {e}", self.dialect)?,
            RunErrorKind::Source(e) => write!(f, "reading the source failed: {e}")?,
            RunErrorKind::BadSource(e) => write!(f, "bad source data: {e}")?,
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
    let mut report = RunReport {
        rows: 0,
        rejected: 0,
        steps: 0,
    };
    for (i, step) in plan.steps.iter().enumerate() {
        let result = match step {
            Step::Sql(sql) => session.execute(sql).await.map_err(RunErrorKind::Sql),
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
                load_stage(session, stage, columns, source, options, &mut report).await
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
                match session.execute("ROLLBACK").await {
                    Ok(()) => err.rolled_back = true,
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
    let per_batch = options
        .batch_rows
        .min(options.batch_values / columns.len().max(1))
        .max(1);
    let mut batch: Vec<Vec<Value>> = Vec::with_capacity(per_batch);
    loop {
        let item = source
            .next_item()
            .map_err(|e: DataError| RunErrorKind::Source(e.to_string()))?;
        let done = item.is_none();
        match item {
            Some(Item::Row(row)) => {
                let values = index
                    .iter()
                    .map(|&i| row.values.get(i).cloned().unwrap_or(Value::Null))
                    .collect();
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
        if batch.len() >= per_batch || (done && !batch.is_empty()) {
            session
                .insert_rows(stage, columns, &batch)
                .await
                .map_err(RunErrorKind::Sql)?;
            report.rows += batch.len() as u64;
            batch.clear();
        }
        if done {
            return Ok(());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::{DataType, Field, Location, Rejected, Row, Schema};
    use crate::sql::{LoadMeta, PeriodColumn, Target, plan_append, plan_replace};
    use crate::{MonthSet, Period};
    use std::future::Future;
    use std::pin::pin;
    use std::task::{Context, Poll, Waker};

    /// The fake session never waits, so one poll finishes each future.
    fn block_on<F: Future>(f: F) -> F::Output {
        let mut f = pin!(f);
        match f.as_mut().poll(&mut Context::from_waker(Waker::noop())) {
            Poll::Ready(v) => v,
            Poll::Pending => panic!("fake session future is pending"),
        }
    }

    #[derive(Default)]
    struct Fake {
        log: Vec<String>,
        /// Values returned by checks, in order (0 when exhausted).
        checks: Vec<i64>,
        fail_on: Option<&'static str>,
    }

    impl Session for Fake {
        fn dialect(&self) -> Dialect {
            Dialect::Postgres
        }
        async fn execute(&mut self, sql: &str) -> Result<(), String> {
            self.log.push(sql.lines().next().unwrap_or("").to_string());
            match self.fail_on {
                Some(p) if sql.starts_with(p) => Err(format!("{p} failed")),
                _ => Ok(()),
            }
        }
        async fn query_i64(&mut self, sql: &str) -> Result<i64, String> {
            self.log
                .push(format!("check {}", sql.lines().next().unwrap()));
            Ok(if self.checks.is_empty() {
                0
            } else {
                self.checks.remove(0)
            })
        }
        async fn insert_rows(
            &mut self,
            _table: &str,
            columns: &[String],
            rows: &[Vec<Value>],
        ) -> Result<(), String> {
            for r in rows {
                assert_eq!(r.len(), columns.len());
            }
            self.log.push(format!("insert {}", rows.len()));
            Ok(())
        }
    }

    struct Rows {
        schema: Schema,
        items: std::vec::IntoIter<Item>,
    }

    impl RecordSource for Rows {
        fn schema(&self) -> &Schema {
            &self.schema
        }
        fn next_item(&mut self) -> Result<Option<Item>, DataError> {
            Ok(self.items.next())
        }
        fn name(&self) -> String {
            "売上.csv".into()
        }
    }

    fn source(n: usize, rejected: usize) -> Rows {
        let mut items: Vec<Item> = (0..n)
            .map(|i| {
                Item::Row(Row {
                    row: i as u64 + 2,
                    // Source columns in another order than the target's.
                    values: vec![Value::Int(100), Value::Text("202611".into())],
                })
            })
            .collect();
        for _ in 0..rejected {
            items.push(Item::Rejected(Rejected {
                location: Location::file("売上.csv").with_row(9),
                reason: "not a number".into(),
                raw: vec![],
            }));
        }
        Rows {
            schema: Schema::new(vec![
                Field::new("金額", DataType::Integer),
                Field::new("対象月", DataType::String),
            ]),
            items: items.into_iter(),
        }
    }

    fn target() -> Target {
        Target {
            table: "売上明細".into(),
            columns: vec!["対象月".into(), "金額".into()],
            history_table: "hoppin_load_history".into(),
            sum_columns: vec!["金額".into()],
        }
    }

    fn replace_plan() -> crate::sql::Plan {
        plan_replace(
            Dialect::Postgres,
            &target(),
            &PeriodColumn::YearMonthText("対象月".into()),
            &MonthSet::from(Period::month(2026, 11).unwrap()),
            &LoadMeta::new("r1"),
        )
        .unwrap()
    }

    #[test]
    fn success_in_batches() {
        let mut s = Fake::default();
        let opts = RunOptions {
            batch_rows: 2,
            ..RunOptions::default()
        };
        let r = block_on(run_plan(&mut s, &replace_plan(), &mut source(5, 0), opts)).unwrap();
        assert_eq!(r.rows, 5);
        assert_eq!(s.log.iter().filter(|l| l.starts_with("insert")).count(), 3);
        assert!(s.log.iter().any(|l| l == "COMMIT"));
        assert!(!s.log.iter().any(|l| l == "ROLLBACK"));
    }

    #[test]
    fn failed_check_inside_transaction_rolls_back() {
        // Two stage checks pass, the row count reconciliation fails.
        let mut s = Fake {
            checks: vec![0, 0, 3],
            ..Fake::default()
        };
        let e = block_on(run_plan(
            &mut s,
            &replace_plan(),
            &mut source(1, 0),
            RunOptions::default(),
        ))
        .unwrap_err();
        assert!(e.rolled_back);
        assert!(matches!(e.kind, RunErrorKind::Check { value: 3, .. }));
        assert!(s.log.iter().any(|l| l == "ROLLBACK"));
        assert!(!s.log.iter().any(|l| l == "COMMIT"));
        let last = s.log.last().unwrap();
        assert!(
            last.starts_with("INSERT INTO \"hoppin_load_history\""),
            "{last}"
        );
        assert!(e.to_string().ends_with("changes were rolled back"));
    }

    #[test]
    fn rejected_rows_stop_before_the_transaction() {
        let mut s = Fake::default();
        let e = block_on(run_plan(
            &mut s,
            &replace_plan(),
            &mut source(1, 1),
            RunOptions::default(),
        ))
        .unwrap_err();
        assert!(!e.rolled_back);
        assert!(e.to_string().contains("売上.csv, row 9: not a number"));
        assert!(!s.log.iter().any(|l| l == "BEGIN"));

        let mut s = Fake::default();
        let r = block_on(run_plan(
            &mut s,
            &replace_plan(),
            &mut source(1, 1),
            RunOptions {
                max_rejected: 1,
                ..RunOptions::default()
            },
        ))
        .unwrap();
        assert_eq!((r.rows, r.rejected), (1, 1));
    }

    #[test]
    fn missing_column_and_sql_error() {
        let mut t = target();
        t.columns.push("店舗".into());
        let plan = plan_append(Dialect::Postgres, &t, &LoadMeta::new("r")).unwrap();
        let e = block_on(run_plan(
            &mut Fake::default(),
            &plan,
            &mut source(1, 0),
            RunOptions::default(),
        ))
        .unwrap_err();
        assert!(e.to_string().contains("column \"店舗\" is not in 売上.csv"));

        let mut s = Fake {
            fail_on: Some("INSERT INTO \"売上明細\""),
            ..Fake::default()
        };
        let e = block_on(run_plan(
            &mut s,
            &replace_plan(),
            &mut source(1, 0),
            RunOptions::default(),
        ))
        .unwrap_err();
        assert!(e.rolled_back);
        assert!(e.to_string().starts_with("PostgreSQL error:"));
    }
}
