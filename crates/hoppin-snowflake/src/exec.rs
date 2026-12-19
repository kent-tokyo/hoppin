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
    mut files: Option<&mut dyn StageFiles>,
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
                        load_stage_copy(exec, stage_table, source, options, &mut totals, None, f)
                            .await
                    }
                    None => load_stage(exec, stage_table, source, options, &mut totals).await,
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

/// One CSV line as [`COPY_FILE_FORMAT`] reads it.
fn csv_line(row: &[Option<String>], out: &mut Vec<u8>) {
    for (i, v) in row.iter().enumerate() {
        if i > 0 {
            out.push(b',');
        }
        if let Some(v) = v {
            out.push(b'"');
            let mut start = 0;
            for (index, byte) in v.bytes().enumerate() {
                if byte == b'"' {
                    out.extend_from_slice(&v.as_bytes()[start..=index]);
                    out.push(b'"');
                    start = index + 1;
                }
            }
            out.extend_from_slice(&v.as_bytes()[start..]);
            out.push(b'"');
        }
    }
    out.push(b'\n');
}

/// Bounded parallel gzip writers produce files for staged uploads.
const STAGE_CHUNK_BYTES: usize = 256 * 1024;
const STAGE_COMPRESSION_WORKERS: usize = 4;
struct StageWriter {
    dir: std::path::PathBuf,
    names: Vec<String>,
    /// The files uploaded so far.
    uploaded: Vec<String>,
    /// `COPY INTO` has seen the files.
    copied: bool,
    current: Option<std::sync::mpsc::SyncSender<Vec<u8>>>,
    buffer: Vec<u8>,
    pending: std::collections::VecDeque<(String, std::thread::JoinHandle<Result<u128, String>>)>,
}

impl StageWriter {
    fn new() -> Result<StageWriter, String> {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        // A counter too: two loads in one process can read the same clock
        // value (Windows), and one would delete the other's files.
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("hoppin-stage-{}-{nanos}-{n}", std::process::id()));
        std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        Ok(StageWriter {
            dir,
            names: Vec::new(),
            uploaded: Vec::new(),
            copied: false,
            current: None,
            buffer: Vec::new(),
            pending: std::collections::VecDeque::new(),
        })
    }

    fn write(&mut self, line: &[u8]) -> Result<(), String> {
        if self.current.is_none() {
            let name = format!("part-{:05}.csv.gz", self.names.len() + 1);
            let path = self.dir.join(&name);
            let (sender, receiver) = std::sync::mpsc::sync_channel::<Vec<u8>>(2);
            let thread = std::thread::spawn(move || {
                let file =
                    std::fs::File::create(&path).map_err(|e| format!("{}: {e}", path.display()))?;
                let mut writer = flate2::write::GzEncoder::new(
                    std::io::BufWriter::new(file),
                    flate2::Compression::fast(),
                );
                let mut compression_ns = 0;
                for chunk in receiver {
                    let started = std::time::Instant::now();
                    writer
                        .write_all(&chunk)
                        .map_err(|e| format!("writing a stage file: {e}"))?;
                    compression_ns += started.elapsed().as_nanos();
                }
                let started = std::time::Instant::now();
                writer
                    .finish()
                    .and_then(|b| b.into_inner().map_err(|e| e.into_error()))
                    .and_then(|f| f.sync_all())
                    .map_err(|e| format!("writing a stage file: {e}"))?;
                compression_ns += started.elapsed().as_nanos();
                Ok(compression_ns)
            });
            self.current = Some(sender);
            self.names.push(name.clone());
            self.pending.push_back((name, thread));
        }
        let mut remaining = line;
        while !remaining.is_empty() {
            let take = remaining.len().min(STAGE_CHUNK_BYTES - self.buffer.len());
            self.buffer.extend_from_slice(&remaining[..take]);
            remaining = &remaining[take..];
            if self.buffer.len() == STAGE_CHUNK_BYTES {
                self.flush_buffer()?;
            }
        }
        Ok(())
    }

    fn flush_buffer(&mut self) -> Result<(), String> {
        if !self.buffer.is_empty() {
            let chunk = std::mem::take(&mut self.buffer);
            self.current
                .as_ref()
                .expect("file open")
                .send(chunk)
                .map_err(|_| "stage compression failed".to_string())?;
        }
        Ok(())
    }

    fn collect_one(&mut self, files: &mut dyn StageFiles) -> Result<(), String> {
        let (name, thread) = self.pending.pop_front().expect("pending compression");
        let compression_ns = thread
            .join()
            .map_err(|_| "stage compression thread panicked".to_string())??;
        files.record_compression_ns(compression_ns);
        files.upload(&name, &self.dir.join(&name))?;
        self.uploaded.push(name);
        Ok(())
    }

    fn finish_file(&mut self, files: &mut dyn StageFiles) -> Result<(), String> {
        if self.current.is_none() {
            return Ok(());
        }
        self.flush_buffer()?;
        self.current.take();
        if self.pending.len() >= STAGE_COMPRESSION_WORKERS {
            self.collect_one(files)?;
        }
        Ok(())
    }

    fn finish_compression(&mut self, files: &mut dyn StageFiles) -> Result<(), String> {
        while !self.pending.is_empty() {
            self.collect_one(files)?;
        }
        Ok(())
    }
}

impl Drop for StageWriter {
    fn drop(&mut self) {
        self.current.take();
        while let Some((_, thread)) = self.pending.pop_front() {
            let _ = thread.join();
        }
        let _ = std::fs::remove_dir_all(&self.dir);
    }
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

/// Load rows into an empty temporary table through an external stage.
/// The source is fully read and uploaded before COPY; files are cleaned up
/// on success or failures before COPY. A failed COPY retains files for diagnosis.
pub async fn load_rows_staged<E: Executor, S: RowSource>(
    exec: &mut E,
    table: &str,
    source: &mut S,
    types: &[String],
    files: &mut dyn StageFiles,
) -> Result<u64, RunError> {
    load_stage_copy(
        exec,
        table,
        source,
        RunOptions::default(),
        &mut [],
        Some(types),
        files,
    )
    .await
    .map_err(|kind| RunError {
        kind,
        step: 0,
        rolled_back: false,
        rollback_error: None,
    })
}

async fn load_stage_copy<E: Executor, S: RowSource>(
    exec: &mut E,
    stage_table: &str,
    source: &mut S,
    options: RunOptions,
    totals: &mut [(String, DecimalTotal)],
    types: Option<&[String]>,
    files: &mut dyn StageFiles,
) -> Result<u64, RunErrorKind> {
    let mut writer = StageWriter::new().map_err(RunErrorKind::Source)?;
    let result = copy_into(
        exec,
        stage_table,
        source,
        StageCopyOptions {
            run: options,
            types,
        },
        totals,
        files,
        &mut writer,
    )
    .await;
    // Even if source reading failed, wait for pending uploads before deleting
    // their remote objects or the local temporary directory.
    let finish = files.finish_uploads();
    let result = match result {
        Ok(rows) => finish.map(|()| rows).map_err(RunErrorKind::Sql),
        Err(error) => Err(error),
    };
    if writer.uploaded.is_empty() {
        return result;
    }
    if result.is_ok() || !writer.copied {
        // Done, or stopped before COPY (a bad row, a refused upload): the
        // files are of no use.
        if let Err(e) = files.remove(&writer.uploaded) {
            // The rows are in; leftover files only cost storage.
            eprintln!(
                "warning: could not delete the stage files in {}: {e}",
                files.location()
            );
        }
    } else {
        // Kept to see what Snowflake was given (its error names the file
        // and line).
        eprintln!(
            "the stage files are kept in {} for a look; delete them when done",
            files.location()
        );
    }
    result
}

struct StageCopyOptions<'a> {
    run: RunOptions,
    types: Option<&'a [String]>,
}

async fn copy_into<E: Executor, S: RowSource>(
    exec: &mut E,
    stage_table: &str,
    source: &mut S,
    options: StageCopyOptions<'_>,
    totals: &mut [(String, DecimalTotal)],
    files: &mut dyn StageFiles,
    writer: &mut StageWriter,
) -> Result<u64, RunErrorKind> {
    let columns = source.columns().to_vec();
    if columns.is_empty() {
        return Err(RunErrorKind::BadSource("the source has no columns".into()));
    }
    let width = columns.len();
    let types = options.types;
    if types.is_some_and(|types| types.len() != width) {
        return Err(RunErrorKind::BadSource(
            "column types do not match source columns".into(),
        ));
    }
    let sums = sum_positions(&columns, totals);
    let json_types = types.filter(|types| {
        types
            .iter()
            .any(|t| matches!(t.as_str(), "VARIANT" | "OBJECT" | "ARRAY"))
    });
    let file_rows = options.run.file_rows.max(1) as u64;
    let location = files.location().to_string();
    let upload = |e: String| RunErrorKind::Sql(format!("uploading to {location}: {e}"));
    let mut total = 0u64;
    let mut line = Vec::new();
    while let Some(mut row) = source.next_row().map_err(RunErrorKind::Source)? {
        prepare_row(&mut row, width, total + 1, &sums, totals)?;
        if let Some(types) = json_types {
            for (i, ty) in types.iter().enumerate() {
                if matches!(ty.as_str(), "VARIANT" | "OBJECT" | "ARRAY")
                    && let Some(text) = &row[i]
                {
                    validate_json_value(ty, text).map_err(|e| {
                        RunErrorKind::BadSource(format!(
                            "row {}, column {}: {e}",
                            total + 1,
                            columns[i]
                        ))
                    })?;
                }
            }
        }
        line.clear();
        csv_line(&row, &mut line);
        writer.write(&line).map_err(RunErrorKind::Source)?;
        total += 1;
        if total.is_multiple_of(file_rows) {
            writer.finish_file(files).map_err(upload)?;
        }
    }
    writer.finish_file(files).map_err(upload)?;
    writer.finish_compression(files).map_err(upload)?;
    files.finish_uploads().map_err(upload)?;
    if total == 0 {
        return Ok(0);
    }
    let cols = columns
        .iter()
        .map(|c| crate::replace::quote_ident(c))
        .collect::<Vec<_>>()
        .join(", ");
    writer.copied = true;
    for chunk in writer.uploaded.chunks(COPY_MAX_FILES) {
        let names = chunk
            .iter()
            .map(|n| crate::replace::quote_str(n))
            .collect::<Vec<_>>()
            .join(", ");
        let from = if let Some(types) = types.filter(|types| {
            types
                .iter()
                .any(|t| matches!(t.as_str(), "VARIANT" | "OBJECT" | "ARRAY" | "BINARY"))
        }) {
            let expressions = types
                .iter()
                .enumerate()
                .map(|(i, ty)| {
                    let column = format!("t.${}", i + 1);
                    match ty.as_str() {
                        "VARIANT" => format!("PARSE_JSON({column})"),
                        "OBJECT" => format!("PARSE_JSON({column})::OBJECT"),
                        "ARRAY" => format!("PARSE_JSON({column})::ARRAY"),
                        "BINARY" => format!("TO_BINARY({column}, 'HEX')"),
                        _ => column,
                    }
                })
                .collect::<Vec<_>>()
                .join(", ");
            format!("(SELECT {expressions} FROM {} t)", files.location())
        } else {
            files.location().to_string()
        };
        let sql = format!(
            "COPY INTO {stage_table} ({cols})\n  FROM {from}\n  FILES = ({names})\n  {COPY_FILE_FORMAT}\n  ON_ERROR = ABORT_STATEMENT"
        );
        exec.execute(&sql)
            .await
            .map_err(|e| RunErrorKind::Sql(e.0))?;
    }
    let loaded = exec
        .query_i64(&format!("SELECT COUNT(*) FROM {stage_table}"))
        .await
        .map_err(|e| RunErrorKind::Sql(e.0))?;
    if loaded != total as i64 {
        return Err(RunErrorKind::Check {
            reason: format!(
                "COPY INTO loaded {loaded} rows from {} files, but {total} were written",
                writer.uploaded.len()
            ),
            value: loaded,
        });
    }
    Ok(total)
}

async fn load_stage<E: Executor, S: RowSource>(
    exec: &mut E,
    stage_table: &str,
    source: &mut S,
    options: RunOptions,
    totals: &mut [(String, DecimalTotal)],
) -> Result<u64, RunErrorKind> {
    let columns = source.columns().to_vec();
    let sums = sum_positions(&columns, totals);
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
            prepare_row(&mut row, width, total + in_batch as u64 + 1, &sums, totals)?;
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
        /// Answer to `SELECT COUNT(*) FROM <stage>` (rows copied in).
        copied: Option<i64>,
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
            if let Some(n) = self.copied
                && sql.starts_with("SELECT COUNT(*) FROM")
                && !sql.contains("WHERE")
            {
                return Ok(n);
            }
            let v = self
                .check_values
                .get(self.checks_seen)
                .copied()
                .unwrap_or(0);
            self.checks_seen += 1;
            Ok(v)
        }
    }

    #[test]
    fn timed_executor_preserves_results_and_counts_failures() {
        let inner = Mock {
            fail_on: Some("bad".into()),
            ..Mock::default()
        };
        let mut timed = TimedExecutor::new(inner);
        block_on(async {
            timed.execute("COPY INTO stage").await.unwrap();
            assert!(timed.execute("bad statement").await.is_err());
            assert_eq!(timed.query_i64("SELECT 0").await.unwrap(), 0);
            timed
                .execute_bound("INSERT", vec![Some("sensitive".into())])
                .await
                .unwrap();
        });
        assert_eq!(timed.timings.calls, 4);
        assert_eq!(timed.inner.binds.len(), 1);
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
    fn complex_values_reject_wrong_json_containers() {
        assert!(validate_json_value("VARIANT", "123456789012345678901234567890").is_ok());
        assert!(validate_json_value("VARIANT", "null").is_ok());
        assert!(validate_json_value("OBJECT", r#"{"x":1}"#).is_ok());
        assert!(validate_json_value("ARRAY", "[1,null]").is_ok());
        assert!(validate_json_value("OBJECT", "[]").is_err());
        assert!(validate_json_value("ARRAY", "{}").is_err());
        assert!(validate_json_value("ARRAY", "null").is_err());
        assert!(validate_json_value("VARIANT", "not json").is_err());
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
            ..RunOptions::default()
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
            ..RunOptions::default()
        };
        // 2 columns, 6 values → 3 rows per insert.
        block_on(run_plan(&mut m, &plan(), &mut source(7), opts)).unwrap();
        let sizes: Vec<usize> = m.binds.iter().map(Vec::len).collect();
        assert_eq!(sizes, [6, 6, 2]);
    }

    /// Keeps the uploaded files' text (gunzipped) and what was removed.
    #[derive(Default)]
    struct FakeStage {
        uploaded: Vec<(String, String)>,
        removed: Vec<String>,
        fail_upload: bool,
        /// Refuse uploads after this many files.
        fail_upload_after: Option<usize>,
        fail_remove: bool,
        fail_finish: bool,
        finish_calls: usize,
        compression_files: usize,
    }

    impl StageFiles for FakeStage {
        fn location(&self) -> &str {
            "@DB.S.HOPPIN_STAGE/load-1/"
        }
        fn record_compression_ns(&mut self, _ns: u128) {
            self.compression_files += 1;
        }
        fn upload(&mut self, name: &str, path: &Path) -> Result<(), String> {
            if self.fail_upload || self.fail_upload_after == Some(self.uploaded.len()) {
                return Err("access denied".into());
            }
            let mut text = String::new();
            std::io::Read::read_to_string(
                &mut flate2::read::GzDecoder::new(std::fs::File::open(path).unwrap()),
                &mut text,
            )
            .unwrap();
            self.uploaded.push((name.to_string(), text));
            Ok(())
        }
        fn finish_uploads(&mut self) -> Result<(), String> {
            self.finish_calls += 1;
            if self.fail_finish {
                return Err("upload failed".into());
            }
            Ok(())
        }
        fn remove(&mut self, names: &[String]) -> Result<(), String> {
            assert!(self.finish_calls > 0, "uploads must finish before cleanup");
            if self.fail_remove {
                return Err("access denied".into());
            }
            self.removed.extend(names.iter().cloned());
            Ok(())
        }
    }

    fn staged(
        m: &mut Mock,
        stage: &mut FakeStage,
        src: &mut VecSource,
        file_rows: usize,
    ) -> Result<RunReport, RunError> {
        let opts = RunOptions {
            file_rows,
            ..RunOptions::default()
        };
        block_on(run_plan_staged(m, &plan(), src, opts, Some(stage)))
    }

    #[test]
    fn copy_into_from_stage_files() {
        let mut m = Mock {
            copied: Some(5),
            ..Mock::default()
        };
        let mut stage = FakeStage::default();
        let r = staged(&mut m, &mut stage, &mut source(5), 2).unwrap();
        assert_eq!(r.rows, 5);
        // No INSERT: 3 files of at most 2 rows, one COPY naming them all.
        assert!(m.binds.is_empty());
        let names: Vec<&str> = stage.uploaded.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(
            names,
            [
                "part-00001.csv.gz",
                "part-00002.csv.gz",
                "part-00003.csv.gz"
            ]
        );
        assert_eq!(stage.uploaded[2].1, "\"202611\",\"4\"\n");
        let copy = m.log.iter().find(|l| l.starts_with("COPY INTO")).unwrap();
        assert!(
            copy.contains("FROM @DB.S.HOPPIN_STAGE/load-1/")
                && copy.contains(
                    "FILES = ('part-00001.csv.gz', 'part-00002.csv.gz', 'part-00003.csv.gz')"
                )
                && copy.contains("ON_ERROR = ABORT_STATEMENT")
                && copy.contains("EMPTY_FIELD_AS_NULL = TRUE"),
            "{copy}"
        );
        assert_eq!(stage.removed.len(), 3);
        // The exact total is still checked after the copy.
        assert!(
            m.log.iter().any(|l| l.contains("EQUAL_NULL")),
            "{:?}",
            m.log
        );
    }

    #[test]
    fn asynchronous_upload_failure_prevents_copy_and_cleans_up() {
        let mut executor = Mock::default();
        let mut stage = FakeStage {
            fail_finish: true,
            ..FakeStage::default()
        };
        let error = staged(&mut executor, &mut stage, &mut source(5), 2).unwrap_err();
        assert!(error.to_string().contains("upload failed"));
        assert!(!executor.log.iter().any(|sql| sql.starts_with("COPY INTO")));
        assert_eq!(stage.removed.len(), 3);
        assert!(stage.finish_calls >= 1);
    }

    #[test]
    fn compression_preserves_rows_larger_than_a_chunk() {
        let mut writer = StageWriter::new().unwrap();
        let mut stage = FakeStage::default();
        let row = format!("{}\n", "日本語\"".repeat(STAGE_CHUNK_BYTES / 4));
        writer.write(row.as_bytes()).unwrap();
        writer.finish_file(&mut stage).unwrap();
        writer.finish_compression(&mut stage).unwrap();
        assert_eq!(stage.uploaded[0].1, row);
        assert_eq!(stage.compression_files, 1);
    }

    #[test]
    fn compression_file_error_stops_before_upload() {
        let mut writer = StageWriter::new().unwrap();
        std::fs::remove_dir(&writer.dir).unwrap();
        let mut stage = FakeStage::default();
        writer.write(b"row\n").unwrap();
        let error = writer
            .finish_file(&mut stage)
            .and_then(|()| writer.finish_compression(&mut stage))
            .unwrap_err();
        assert!(!error.is_empty());
        assert!(stage.uploaded.is_empty());
    }

    #[test]
    fn source_failure_waits_for_uploads_before_cleanup() {
        let mut executor = Mock::default();
        let mut stage = FakeStage::default();
        let mut rows = VecSource::new(
            vec!["年月".into(), "金額".into()],
            vec![
                vec![Some("202611".into()), Some("1".into())],
                vec![Some("202611".into()), Some("2".into())],
                vec![Some("202611".into()), Some("3".into())],
                vec![Some("202611".into()), Some("4".into())],
                vec![Some("202611".into()), Some("5".into())],
                vec![Some("202611".into()), Some("6".into())],
                vec![Some("202611".into()), Some("7".into())],
                vec![Some("202611".into()), Some("8".into())],
                vec![Some("202611".into())],
            ],
        );
        let error = staged(&mut executor, &mut stage, &mut rows, 2).unwrap_err();
        assert!(matches!(error.kind, RunErrorKind::BadSource(_)));
        assert_eq!(stage.finish_calls, 1);
        assert_eq!(stage.removed, vec!["part-00001.csv.gz"]);
        assert!(!executor.log.iter().any(|sql| sql.starts_with("COPY INTO")));
    }

    #[test]
    fn stage_files_keep_every_value() {
        let mut m = Mock {
            copied: Some(1),
            ..Mock::default()
        };
        let mut stage = FakeStage::default();
        let mut src = VecSource::new(
            vec!["年月".into(), "金額".into(), "備考".into(), "空".into()],
            vec![vec![
                Some("202611".into()),
                Some("1,234.50".into()),
                Some("𠮷野家 \"特盛\"\n2行目".into()),
                Some(String::new()),
            ]],
        );
        let opts = RunOptions::default();
        block_on(run_plan_staged(
            &mut m,
            &plan(),
            &mut src,
            opts,
            Some(&mut stage),
        ))
        .unwrap();
        // Amounts become plain numbers; quotes doubled; "" is an empty
        // string, an empty field would be NULL.
        assert_eq!(
            stage.uploaded[0].1,
            "\"202611\",\"1234.50\",\"𠮷野家 \"\"特盛\"\"\n2行目\",\"\"\n"
        );
        let mut line = Vec::new();
        csv_line(&[None, Some("a".into())], &mut line);
        assert_eq!(line, b",\"a\"\n");
        line.clear();
        csv_line(
            &[Some("\"a\"\"".into()), Some("日本語,\n".into()), None],
            &mut line,
        );
        assert_eq!(
            line,
            concat!("\"\"\"a", "\"\"\"\"\"", ",\"日本語,\n\",\n").as_bytes()
        );
    }

    #[test]
    fn copy_failures_stop_and_keep_the_files() {
        // Fewer rows arrived than were written.
        let mut m = Mock {
            copied: Some(4),
            ..Mock::default()
        };
        let mut stage = FakeStage::default();
        let e = staged(&mut m, &mut stage, &mut source(5), 2).unwrap_err();
        assert!(
            e.to_string()
                .contains("COPY INTO loaded 4 rows from 3 files, but 5 were written"),
            "{e}"
        );
        // Kept to look at.
        assert!(stage.removed.is_empty());
        // COPY rejected by Snowflake.
        let mut m = Mock {
            fail_on: Some("COPY INTO".into()),
            ..Mock::default()
        };
        let mut stage = FakeStage::default();
        let e = staged(&mut m, &mut stage, &mut source(3), 10).unwrap_err();
        assert!(e.to_string().starts_with("Snowflake error: boom"), "{e}");
        assert!(stage.removed.is_empty());
        // Upload refused: nothing copied.
        let mut m = Mock::default();
        let mut stage = FakeStage {
            fail_upload: true,
            ..FakeStage::default()
        };
        let e = staged(&mut m, &mut stage, &mut source(3), 10).unwrap_err();
        assert!(
            e.to_string()
                .contains("uploading to @DB.S.HOPPIN_STAGE/load-1/: access denied"),
            "{e}"
        );
        assert!(!m.log.iter().any(|l| l.starts_with("COPY INTO")));
    }

    #[test]
    fn stage_failures_before_copy_clean_up() {
        // The second upload is refused: the first file is deleted, nothing
        // is copied, the target is not touched.
        let mut m = Mock::default();
        let mut stage = FakeStage {
            fail_upload_after: Some(1),
            ..FakeStage::default()
        };
        let e = staged(&mut m, &mut stage, &mut source(5), 2).unwrap_err();
        assert!(e.to_string().contains("access denied"), "{e}");
        assert_eq!(stage.removed, ["part-00001.csv.gz"]);
        assert!(!m.log.iter().any(|l| l.starts_with("COPY INTO")));
        assert!(!m.log.iter().any(|l| l.starts_with("DELETE")));
        assert!(!m.log.contains(&"BEGIN TRANSACTION".to_string()));

        // A bad row after two files went up: same.
        let mut m = Mock::default();
        let mut stage = FakeStage::default();
        let mut rows: Vec<Vec<Option<String>>> = (0..11)
            .map(|i| vec![Some("202611".into()), Some(i.to_string())])
            .collect();
        rows[10].pop();
        let mut src = VecSource::new(vec!["年月".into(), "金額".into()], rows);
        let e = staged(&mut m, &mut stage, &mut src, 2).unwrap_err();
        assert!(matches!(e.kind, RunErrorKind::BadSource(_)), "{e}");
        assert_eq!(stage.removed.len(), 2);
        assert!(!m.log.iter().any(|l| l.starts_with("COPY INTO")));

        // No rows: nothing uploaded or copied.
        let mut m = Mock::default();
        let mut stage = FakeStage::default();
        let mut src = VecSource::new(vec!["年月".into(), "金額".into()], vec![]);
        let r = staged(&mut m, &mut stage, &mut src, 2).unwrap();
        assert_eq!(r.rows, 0);
        assert!(stage.uploaded.is_empty());
        assert!(!m.log.iter().any(|l| l.starts_with("COPY INTO")));
    }

    #[test]
    fn copy_in_chunks_and_failures_after_copy() {
        // 1,001 files: two COPY statements (Snowflake takes at most 1,000
        // names in FILES).
        let mut m = Mock {
            copied: Some(1001),
            ..Mock::default()
        };
        let mut stage = FakeStage::default();
        let r = staged(&mut m, &mut stage, &mut source(1001), 1).unwrap();
        assert_eq!(r.rows, 1001);
        let copies: Vec<&String> = m
            .log
            .iter()
            .filter(|l| l.starts_with("COPY INTO"))
            .collect();
        assert_eq!(copies.len(), 2);
        assert!(copies[1].contains("FILES = ('part-01001.csv.gz')"));
        assert_eq!(stage.removed.len(), 1001);

        // The second COPY fails: the run stops before the target changes
        // and every file is kept to look at.
        let mut m = Mock {
            fail_on: Some("part-01001".into()),
            ..Mock::default()
        };
        let mut stage = FakeStage::default();
        let e = staged(&mut m, &mut stage, &mut source(1001), 1).unwrap_err();
        assert!(e.to_string().contains("boom"), "{e}");
        assert!(stage.removed.is_empty());
        assert!(!m.log.iter().any(|l| l.starts_with("DELETE")));
        assert!(m.log.last().unwrap().contains("'failed'"));

        // The rows are in but the files cannot be deleted: only a warning.
        let mut m = Mock {
            copied: Some(3),
            ..Mock::default()
        };
        let mut stage = FakeStage {
            fail_remove: true,
            ..FakeStage::default()
        };
        assert_eq!(
            staged(&mut m, &mut stage, &mut source(3), 2).unwrap().rows,
            3
        );
        assert!(m.log.contains(&"COMMIT".to_string()));

        // Replacing the month fails inside the transaction: rolled back.
        let mut m = Mock {
            copied: Some(3),
            fail_on: Some("DELETE FROM".into()),
            ..Mock::default()
        };
        let mut stage = FakeStage::default();
        let e = staged(&mut m, &mut stage, &mut source(3), 2).unwrap_err();
        assert!(e.rolled_back, "{e}");
        assert!(!m.log.contains(&"COMMIT".to_string()));
    }
}
