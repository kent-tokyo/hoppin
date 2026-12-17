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

use crate::replace::{ReplacePlan, Step};
use hoppin_core::number::{DecimalTotal, parse_number};
use hoppin_core::sql::{ChangeCheck, Comparison, enforce_max_change};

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
}

impl Default for RunOptions {
    fn default() -> Self {
        RunOptions {
            batch_rows: MAX_VALUES_ROWS,
            batch_values: 16_000,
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
                match load_stage(exec, stage_table, source, options, &mut totals).await {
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

async fn load_stage<E: Executor, S: RowSource>(
    exec: &mut E,
    stage_table: &str,
    source: &mut S,
    options: RunOptions,
    totals: &mut [(String, DecimalTotal)],
) -> Result<u64, RunErrorKind> {
    let columns = source.columns().to_vec();
    // Position of each sum column in the rows, with its total.
    let sums: Vec<(usize, usize)> = totals
        .iter()
        .enumerate()
        .filter_map(|(t, (c, _))| columns.iter().position(|x| x == c).map(|i| (i, t)))
        .collect();
    if columns.is_empty() {
        return Err(RunErrorKind::BadSource("the source has no columns".into()));
    }
    let width = columns.len();
    let cols = columns
        .iter()
        .map(|c| crate::replace::quote_ident(c))
        .collect::<Vec<_>>()
        .join(", ");
    let placeholders = format!("({})", vec!["?"; width].join(", "));
    let per_batch = options
        .batch_rows
        .min(MAX_VALUES_ROWS)
        .min(options.batch_values / width)
        .max(1);

    let mut total = 0u64;
    let mut batch: Vec<Option<String>> = Vec::with_capacity(per_batch * width);
    let mut in_batch = 0usize;
    loop {
        let row = source.next_row().map_err(RunErrorKind::Source)?;
        let done = row.is_none();
        if let Some(mut row) = row {
            if row.len() != width {
                return Err(RunErrorKind::BadSource(format!(
                    "row {} has {} values, expected {width}",
                    total + in_batch as u64 + 1,
                    row.len()
                )));
            }
            // Amounts such as `1,234` or `▲5` are loaded as plain numbers
            // (Snowflake would reject them) and totalled exactly.
            for &(i, t) in &sums {
                let (column, sum) = &mut totals[t];
                let Some(text) = &row[i] else { continue };
                let n = parse_number(text).ok_or_else(|| {
                    RunErrorKind::BadSource(format!(
                        "row {}, column {column}: {text:?} is not a number, so it cannot be totalled",
                        total + in_batch as u64 + 1
                    ))
                })?;
                sum.add(&n)
                    .map_err(|e| RunErrorKind::BadSource(format!("column {column}: {e}")))?;
                row[i] = Some(n);
            }
            batch.extend(row);
            in_batch += 1;
        }
        if in_batch > 0 && (in_batch == per_batch || done) {
            let sql = format!(
                "INSERT INTO {stage_table} ({cols}) VALUES {}",
                vec![placeholders.as_str(); in_batch].join(", ")
            );
            exec.execute_bound(&sql, std::mem::take(&mut batch))
                .await
                .map_err(|e| RunErrorKind::Sql(e.0))?;
            total += in_batch as u64;
            in_batch = 0;
        }
        if done {
            return Ok(total);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::replace::{LoadMeta, PeriodColumn, ReplaceTarget, plan_replace_period};
    use hoppin_core::Period;

    /// Records statements; answers checks from a script.
    #[derive(Default)]
    struct Mock {
        log: Vec<String>,
        binds: Vec<Vec<Option<String>>>,
        /// Value returned by the n-th check (default 0).
        check_values: Vec<i64>,
        checks_seen: usize,
        /// Fail any statement containing this text.
        fail_on: Option<String>,
    }

    impl Executor for Mock {
        async fn execute(&mut self, sql: &str) -> Result<(), ExecError> {
            self.log.push(sql.to_string());
            match &self.fail_on {
                Some(f) if sql.contains(f.as_str()) => Err(ExecError(format!("boom: {f}"))),
                _ => Ok(()),
            }
        }
        async fn execute_bound(
            &mut self,
            sql: &str,
            binds: Vec<Option<String>>,
        ) -> Result<(), ExecError> {
            self.binds.push(binds);
            self.execute(sql).await
        }
        async fn query_i64(&mut self, sql: &str) -> Result<i64, ExecError> {
            self.log.push(sql.to_string());
            let v = self
                .check_values
                .get(self.checks_seen)
                .copied()
                .unwrap_or(0);
            self.checks_seen += 1;
            Ok(v)
        }
    }

    fn plan() -> ReplacePlan {
        plan_with(LoadMeta {
            source_files: vec!["売上_202611.csv".into()],
            ..LoadMeta::new("run-1")
        })
    }

    fn plan_with(meta: LoadMeta) -> ReplacePlan {
        let t = ReplaceTarget {
            table: "DB.S.売上".into(),
            period_column: PeriodColumn::YearMonthText("年月".into()),
            columns: vec!["年月".into(), "金額".into()],
            history_table: "DB.S.HOPPIN_LOAD_HISTORY".into(),
            sum_columns: vec!["金額".into()],
            max_change: None,
        };
        plan_replace_period(&t, Period::parse("202611").unwrap(), &meta).unwrap()
    }

    /// A source that reports file hashes computed while reading.
    struct HashedSource(VecSource, Vec<String>);

    impl RowSource for HashedSource {
        fn columns(&self) -> &[String] {
            self.0.columns()
        }
        fn next_row(&mut self) -> Result<Option<Vec<Option<String>>>, String> {
            self.0.next_row()
        }
        fn source_hashes(&self) -> Option<Vec<String>> {
            Some(self.1.clone())
        }
    }

    fn source(n: usize) -> VecSource {
        VecSource::new(
            vec!["年月".into(), "金額".into()],
            (0..n)
                .map(|i| vec![Some("202611".into()), Some(i.to_string())])
                .collect(),
        )
    }

    fn block_on<F: std::future::Future>(f: F) -> F::Output {
        tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap()
            .block_on(f)
    }

    /// Lists fixed column names for `query_strings`.
    struct Columns(Option<Vec<String>>, Vec<String>);

    impl Executor for Columns {
        async fn execute(&mut self, _: &str) -> Result<(), ExecError> {
            Ok(())
        }
        async fn execute_bound(
            &mut self,
            _: &str,
            _: Vec<Option<String>>,
        ) -> Result<(), ExecError> {
            Ok(())
        }
        async fn query_i64(&mut self, _: &str) -> Result<i64, ExecError> {
            Ok(0)
        }
        async fn query_strings(&mut self, sql: &str) -> Result<Option<Vec<String>>, ExecError> {
            self.1.push(sql.to_string());
            Ok(self.0.clone())
        }
    }

    #[test]
    fn target_columns_are_checked_with_case() {
        let cols = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let mut e = Columns(Some(cols(&["SALES_NO", "売上日", "LOADED_AT"])), Vec::new());
        block_on(check_target_columns(
            &mut e,
            "DB.S.売上",
            &cols(&["SALES_NO", "売上日"]),
        ))
        .unwrap();
        assert_eq!(
            e.1[0],
            "SELECT COLUMN_NAME FROM \"DB\".INFORMATION_SCHEMA.COLUMNS WHERE TABLE_SCHEMA = 'S' \
             AND TABLE_NAME = '売上' ORDER BY ORDINAL_POSITION"
        );
        let err = block_on(check_target_columns(
            &mut e,
            "DB.S.売上",
            &cols(&["sales_no", "loaded_at"]),
        ))
        .unwrap_err();
        assert!(err.contains("did you mean SALES_NO?"), "{err}");
        assert!(
            err.contains("sales_no → SALES_NO, loaded_at → LOADED_AT"),
            "{err}"
        );
        // A table that is not found (wrong case, no access).
        let mut empty = Columns(Some(Vec::new()), Vec::new());
        let err = block_on(check_target_columns(&mut empty, "s.t", &cols(&["A"]))).unwrap_err();
        assert!(err.contains("table s.t not found"), "{err}");
        // Executors that cannot list rows skip the check.
        let mut none = Columns(None, Vec::new());
        block_on(check_target_columns(&mut none, "T", &cols(&["x"]))).unwrap();
        assert!(columns_query("T").contains("CURRENT_SCHEMA()"));
        assert!(columns_query("S.T").starts_with("SELECT COLUMN_NAME FROM INFORMATION_SCHEMA"));
    }

    #[test]
    fn unchanged_check_reads_history_only() {
        let mut m = Mock {
            check_values: vec![1],
            ..Mock::default()
        };
        let p = plan_with(LoadMeta {
            source_files: vec!["売上_202611.csv".into()],
            source_hashes: vec!["sha256:ab".into()],
            ..LoadMeta::new("run-1")
        });
        assert!(block_on(is_unchanged(&mut m, &p)).unwrap());
        assert_eq!(m.log.len(), 3);
        assert!(m.log[0].starts_with("CREATE TABLE IF NOT EXISTS"));
        assert!(m.log[1].contains("ADD COLUMN IF NOT EXISTS fingerprint"));
        assert!(m.log[2].contains("WHERE fingerprint = 'sha256:"));
        let mut m = Mock::default();
        assert!(!block_on(is_unchanged(&mut m, &p)).unwrap());
        // Hashes not known before the run: never unchanged, nothing queried.
        let mut m = Mock::default();
        assert!(!block_on(is_unchanged(&mut m, &plan())).unwrap());
        assert!(m.log.is_empty());
    }

    #[test]
    fn hashes_read_while_loading_are_recorded() {
        let mut m = Mock::default();
        let p = plan();
        let mut src = HashedSource(source(2), vec!["sha256:ab".into()]);
        block_on(run_plan(&mut m, &p, &mut src, RunOptions::default())).unwrap();
        let rec = m
            .log
            .iter()
            .find(|s| s.contains("HOPPIN_LOAD_HISTORY\" (load_id"))
            .unwrap();
        let fp = p
            .record
            .fingerprint(Some(&["sha256:ab".to_string()]))
            .unwrap();
        assert!(
            rec.contains(&format!("'sha256:ab', '{fp}', COUNT(*)")),
            "{rec}"
        );
        // The same fingerprint as a plan made with the hash known up front,
        // so a later --skip-unchanged run recognizes this load.
        let pre = plan_with(LoadMeta {
            source_files: vec!["売上_202611.csv".into()],
            source_hashes: vec!["sha256:ab".into()],
            ..LoadMeta::new("run-2")
        });
        assert!(pre.unchanged_check.unwrap().contains(&fp));
    }

    #[test]
    fn successful_run_commits() {
        let mut m = Mock::default();
        let opts = RunOptions {
            batch_rows: 2,
            batch_values: 100,
        };
        let r = block_on(run_plan(&mut m, &plan(), &mut source(5), opts)).unwrap();
        assert_eq!(r.rows, 5);
        // 5 rows in batches of 2 → 3 inserts.
        let inserts: Vec<_> = m
            .log
            .iter()
            .filter(|s| s.starts_with(r#"INSERT INTO "DB"."S"."HOPPIN_STAGE"#))
            .collect();
        assert_eq!(inserts.len(), 3);
        assert!(
            inserts[0].ends_with("VALUES (?, ?), (?, ?)"),
            "{}",
            inserts[0]
        );
        assert!(inserts[2].ends_with("VALUES (?, ?)"));
        assert_eq!(m.binds[2], vec![Some("202611".into()), Some("4".into())]);
        assert!(m.log.contains(&"COMMIT".to_string()));
        assert!(!m.log.contains(&"ROLLBACK".to_string()));
        assert!(!m.log.iter().any(|s| s.contains("'failed'")));
    }

    #[test]
    fn stage_check_failure_stops_before_touching_target() {
        // First check (rows outside the months) returns 3.
        let mut m = Mock {
            check_values: vec![3],
            ..Mock::default()
        };
        let err = block_on(run_plan(
            &mut m,
            &plan(),
            &mut source(1),
            RunOptions::default(),
        ))
        .unwrap_err();
        assert!(matches!(err.kind, RunErrorKind::Check { value: 3, .. }));
        assert!(!err.rolled_back);
        assert!(!m.log.iter().any(|s| s.starts_with("DELETE")));
        assert!(!m.log.contains(&"BEGIN TRANSACTION".to_string()));
        assert!(m.log.last().unwrap().contains("'failed'"));
        assert!(err.to_string().contains("not changed"));
    }

    fn guarded_plan(max_percent: u32) -> ReplacePlan {
        let t = ReplaceTarget {
            table: "DB.S.売上".into(),
            period_column: PeriodColumn::YearMonthText("年月".into()),
            columns: vec!["年月".into(), "金額".into()],
            history_table: "DB.S.HOPPIN_LOAD_HISTORY".into(),
            sum_columns: vec!["金額".into()],
            max_change: Some(max_percent),
        };
        let meta = LoadMeta {
            source_files: vec!["売上_202611.csv".into()],
            ..LoadMeta::new("run-1")
        };
        plan_replace_period(&t, Period::parse("202611").unwrap(), &meta).unwrap()
    }

    #[test]
    fn max_change_stops_before_the_transaction() {
        // Stage checks (2) and the source total pass; then rows 100 → 10,
        // 金額 5,000 → 500 (-90.00%).
        let mut m = Mock {
            check_values: vec![0, 0, 0, 100, 10, 5000, 500, -9000],
            ..Mock::default()
        };
        let err = block_on(run_plan(
            &mut m,
            &guarded_plan(30),
            &mut source(10),
            RunOptions::default(),
        ))
        .unwrap_err();
        assert!(matches!(err.kind, RunErrorKind::TooMuchChange(_)), "{err}");
        let msg = err.to_string();
        assert!(msg.contains("202611  rows  100 → 10  (-90.0%)"), "{msg}");
        assert!(msg.contains("202611  金額  5,000 → 500  (-90.0%)"), "{msg}");
        assert!(msg.contains("Nothing was deleted or loaded"), "{msg}");
        assert!(!m.log.contains(&"BEGIN TRANSACTION".to_string()));
        assert!(m.log.last().unwrap().contains("'failed'"));
    }

    #[test]
    fn max_change_within_the_limit_commits_and_reports() {
        let mut m = Mock {
            check_values: vec![0, 0, 0, 100, 110, 5000, 5500, 1000],
            ..Mock::default()
        };
        let report = block_on(run_plan(
            &mut m,
            &guarded_plan(30),
            &mut source(10),
            RunOptions::default(),
        ))
        .unwrap();
        assert_eq!(report.comparisons.len(), 2);
        assert_eq!(report.comparisons[1].change_bp, Some(1000));
        assert!(m.log.contains(&"COMMIT".to_string()));
        let compare = m
            .log
            .iter()
            .position(|s| s.starts_with("SELECT COUNT(*) FROM \"DB\".\"S\".\"売上\" WHERE"))
            .unwrap();
        let begin = m.log.iter().position(|s| s == "BEGIN TRANSACTION").unwrap();
        assert!(compare < begin);
    }

    #[test]
    fn reconciliation_failure_rolls_back() {
        // Stage checks pass, row-count reconciliation is off by 2.
        let mut m = Mock {
            check_values: vec![0, 0, 0, 2],
            ..Mock::default()
        };
        let err = block_on(run_plan(
            &mut m,
            &plan(),
            &mut source(1),
            RunOptions::default(),
        ))
        .unwrap_err();
        assert!(err.rolled_back);
        let rb = m.log.iter().position(|s| s == "ROLLBACK").unwrap();
        assert!(m.log.iter().position(|s| s.starts_with("DELETE")).unwrap() < rb);
        assert!(!m.log.contains(&"COMMIT".to_string()));
        assert!(m.log[rb + 1].contains("'failed'"));
        assert!(err.to_string().contains("rolled back"));
    }

    fn amounts(values: &[&str]) -> VecSource {
        VecSource::new(
            vec!["年月".into(), "金額".into()],
            values
                .iter()
                .map(|v| vec![Some("202611".into()), Some(v.to_string())])
                .collect(),
        )
    }

    #[test]
    fn formatted_amounts_load_as_numbers_and_match_the_source_total() {
        let mut m = Mock::default();
        block_on(run_plan(
            &mut m,
            &plan(),
            &mut amounts(&["1,234.00", "▲234"]),
            RunOptions::default(),
        ))
        .unwrap();
        assert_eq!(
            m.binds[0],
            [
                Some("202611".into()),
                Some("1234.00".into()),
                Some("202611".into()),
                Some("-234".into())
            ]
        );
        let check = m
            .log
            .iter()
            .find(|s| s.contains("EQUAL_NULL((SELECT SUM(\"金額\")"))
            .unwrap();
        assert!(check.ends_with("1000), 0, 1)"), "{check}");

        // The stage total differs from the source: stop before the delete.
        let mut m = Mock {
            check_values: vec![0, 0, 1],
            ..Mock::default()
        };
        let err = block_on(run_plan(
            &mut m,
            &plan(),
            &mut amounts(&["1.005"]),
            RunOptions::default(),
        ))
        .unwrap_err();
        assert!(!err.rolled_back);
        assert!(err.to_string().contains("(source total 1.005)"), "{err}");
        assert!(!m.log.iter().any(|s| s.starts_with("DELETE")));

        let err = block_on(run_plan(
            &mut Mock::default(),
            &plan(),
            &mut amounts(&["1", "12円"]),
            RunOptions::default(),
        ))
        .unwrap_err();
        assert!(
            err.to_string()
                .contains("row 2, column 金額: \"12円\" is not a number"),
            "{err}"
        );
    }

    #[test]
    fn sql_error_inside_transaction_rolls_back() {
        let mut m = Mock {
            fail_on: Some("DELETE FROM".into()),
            ..Mock::default()
        };
        let err = block_on(run_plan(
            &mut m,
            &plan(),
            &mut source(1),
            RunOptions::default(),
        ))
        .unwrap_err();
        assert!(matches!(err.kind, RunErrorKind::Sql(_)));
        assert!(err.rolled_back);
    }

    #[test]
    fn bad_row_width_is_reported() {
        let mut m = Mock::default();
        let mut src = VecSource::new(
            vec!["年月".into(), "金額".into()],
            vec![vec![Some("202611".into())]],
        );
        let err = block_on(run_plan(&mut m, &plan(), &mut src, RunOptions::default())).unwrap_err();
        assert!(matches!(err.kind, RunErrorKind::BadSource(_)));
        assert!(!m.log.iter().any(|s| s.starts_with("DELETE")));
    }

    #[test]
    fn batch_size_respects_value_limit() {
        let mut m = Mock::default();
        let opts = RunOptions {
            batch_rows: 1_000,
            batch_values: 6,
        };
        // 2 columns, 6 values → 3 rows per insert.
        block_on(run_plan(&mut m, &plan(), &mut source(7), opts)).unwrap();
        let sizes: Vec<usize> = m.binds.iter().map(Vec::len).collect();
        assert_eq!(sizes, [6, 6, 2]);
    }
}
