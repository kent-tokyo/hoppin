//! Period replace ("洗い替え") plans for Snowflake.
//!
//! A replace load swaps out exactly the selected months of a target table:
//!
//! 1. Create a temporary stage table shaped like the target.
//! 2. Load the source files into the stage table (`COPY INTO`).
//! 3. Check the stage: every row must fall in the selected months, and every
//!    selected month must have rows. Otherwise stop before touching the target.
//! 4. In one transaction: `DELETE` the selected months, `INSERT` from the
//!    stage, and record the load in a history table, then `COMMIT`.
//!
//! Re-running the same load gives the same result (no double registration),
//! and a failure before `COMMIT` leaves the target as it was.

use hoppin_core::fingerprint::LoadFingerprint;
use hoppin_core::sql::{ChangeCheck, Dialect, change_checks};
use hoppin_core::{Granularity, MonthSet, Period};

/// How the target table records which month a row belongs to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PeriodColumn {
    /// A text column holding `YYYYMM` (for example `対象月 = '202611'`).
    YearMonthText(String),
    /// A `DATE` / `TIMESTAMP` column (for example `売上日`).
    Date(String),
}

/// Settings for a period replace load.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReplaceTarget {
    /// Target table, optionally qualified (`DB.SCHEMA.TABLE`). Each part is quoted.
    pub table: String,
    /// Column that decides the month of each row.
    pub period_column: PeriodColumn,
    /// Columns to copy from the stage into the target.
    pub columns: Vec<String>,
    /// Load history table, optionally qualified. Created if missing.
    pub history_table: String,
    /// Numeric columns whose totals must match between the source files and
    /// the target after the load (for example `金額`). Row counts are always
    /// checked.
    pub sum_columns: Vec<String>,
    /// Stop before deleting anything when a month's row count or a sum
    /// column's total differs from the rows already in the target by more
    /// than this percentage (`--max-change`). `None`: no comparison.
    pub max_change: Option<u32>,
}

/// One step of a replace plan, run in order by the executor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// Run a statement.
    Sql(String),
    /// Load the source files into the stage table (done by the loader).
    LoadStage { stage_table: String },
    /// Run a `SELECT` that returns one number; anything but 0 aborts the
    /// load (with `ROLLBACK` if a transaction is open).
    ExpectZero { sql: String, reason: String },
    /// Compare `sum_sql` (a `SUM` over the stage) with the exact total of
    /// `column` computed while reading the source files; a difference
    /// aborts the load.
    ExpectSourceTotal {
        column: String,
        sum_sql: String,
        reason: String,
    },
    /// Record the load in the history table ([`ReplacePlan::record`]). Run
    /// after the files are read, so content hashes computed while reading
    /// can be recorded.
    RecordLoad,
    /// Compare one period's rows in the target with the stage
    /// (`--max-change`); collected for [`Step::EnforceMaxChange`].
    CompareExisting(ChangeCheck),
    /// Stop when a comparison differs by more than `max_percent`.
    EnforceMaxChange { max_percent: u32 },
}

/// A full replace plan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReplacePlan {
    /// Months loaded from the source files (required as input).
    pub months: MonthSet,
    /// Months deleted from the target: `months` plus cleared months.
    pub deleted: MonthSet,
    pub steps: Vec<Step>,
    /// The load history row (success or failure).
    pub record: HistoryRecord,
    /// Creates the load history table if missing, and adds columns that
    /// older Hoppin versions did not create (also the plan's first steps).
    pub history_setup: Vec<String>,
    /// For `--skip-unchanged`: returns 1 when the newest successful load into
    /// the target has the same fingerprint as this plan, 0 otherwise. `None`
    /// when the file hashes are not known before the run.
    pub unchanged_check: Option<String>,
}

/// The load history row of a plan, with its fingerprint.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryRecord {
    history: String,
    /// `load_id, target_table, periods, skipped_periods, cleared_periods, source_files`.
    values: String,
    /// `FROM <stage>` for the row count, or `None` (count 0).
    stage: Option<String>,
    load_id: String,
    /// Hashes known when planning (`LoadMeta::source_hashes`).
    known_hashes: Vec<String>,
    /// Fingerprint inputs; `files` hashes are filled in when known.
    fingerprint: LoadFingerprint,
}

impl HistoryRecord {
    /// The file hashes to record: given ones, else those known when planning.
    fn hashes<'a>(&'a self, hashes: Option<&'a [String]>) -> Option<&'a [String]> {
        if self.fingerprint.files.is_empty() {
            return Some(&[]);
        }
        hashes
            .filter(|h| !h.is_empty())
            .or_else(|| (!self.known_hashes.is_empty()).then_some(self.known_hashes.as_slice()))
    }

    /// The plan's fingerprint, once the file hashes are known.
    pub fn fingerprint(&self, hashes: Option<&[String]>) -> Option<String> {
        let hashes = self.hashes(hashes)?;
        let mut fp = self.fingerprint.clone();
        if hashes.len() != fp.files.len() {
            return None;
        }
        for (f, h) in fp.files.iter_mut().zip(hashes) {
            f.1 = h.clone();
        }
        Some(fp.digest())
    }

    fn hash_values(&self, hashes: Option<&[String]>) -> String {
        let h = match self.hashes(hashes) {
            Some(h) => quote_str(&h.join("\n")),
            None => "NULL".into(),
        };
        let fp = self
            .fingerprint(hashes)
            .map_or_else(|| "NULL".to_string(), |f| quote_str(&f));
        format!("{h}, {fp}")
    }

    /// `INSERT` for a successful load (inside the transaction).
    pub fn success_sql(&self, hashes: Option<&[String]>) -> String {
        let hv = self.hash_values(hashes);
        match &self.stage {
            Some(stage) => format!(
                "INSERT INTO {} ({HISTORY_COLS})\n  SELECT {}, {hv}, COUNT(*) FROM {stage}",
                self.history, self.values
            ),
            None => format!(
                "INSERT INTO {} ({HISTORY_COLS})\n  VALUES ({}, {hv}, 0)",
                self.history, self.values
            ),
        }
    }

    /// `INSERT` for a failed run with its error message (after `ROLLBACK`).
    pub fn failure_sql(&self, error: &str, hashes: Option<&[String]>) -> String {
        format!(
            "INSERT INTO {} ({HISTORY_COLS}, status, error)\n  VALUES ({}, {}, 0, 'failed', {})",
            self.history,
            self.values,
            self.hash_values(hashes),
            quote_str(error)
        )
    }
}

const HISTORY_COLS: &str = "load_id, target_table, periods, skipped_periods, cleared_periods, \
     source_files, source_hashes, fingerprint, row_count";

impl ReplacePlan {
    /// The run id recorded in the load history.
    pub fn load_id(&self) -> &str {
        &self.record.load_id
    }

    /// The plan as an annotated SQL script, for dry runs and review.
    pub fn to_sql_script(&self) -> String {
        let mut out = format!(
            "-- Hoppin period replace: load {}, delete {}\n",
            or_none(&self.months),
            or_none(&self.deleted)
        );
        for step in &self.steps {
            match step {
                Step::Sql(sql) => out.push_str(&format!("{sql};\n")),
                Step::LoadStage { stage_table } => out.push_str(&format!(
                    "-- [load] source files are loaded into {stage_table} here (COPY INTO)\n"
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
                Step::RecordLoad => {
                    if self.record.hashes(None).is_none() {
                        out.push_str(
                            "-- [record] file hashes and fingerprint are computed while loading\n",
                        );
                    }
                    out.push_str(&format!("{};\n", self.record.success_sql(None)));
                }
            }
        }
        out
    }
}

/// What a load records in the history table.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LoadMeta {
    /// Identifies this run.
    pub load_id: String,
    /// Source files loaded.
    pub source_files: Vec<String>,
    /// Content hash of each source file (same order as `source_files`), for
    /// example `sha256:…`. Empty when unknown (dry runs of missing files).
    pub source_hashes: Vec<String>,
    /// Requested months left untouched because no file covered them.
    pub skipped: Vec<Period>,
    /// Requested months with no file whose rows are deleted anyway
    /// (`--on-missing delete`). They are deleted but not required as input.
    pub cleared: Vec<Period>,
    /// Settings used to read the source files (encoding, header, NULL
    /// rules, …), part of the load fingerprint.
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

/// Error building a plan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlanError {
    ExistingTables(String),
    NoMonths,
    NoColumns,
    /// Days were selected but the period column holds `YYYYMM` months.
    DaysNeedDateColumn(String),
    /// The period column is not among the columns loaded into the target.
    PeriodColumnNotLoaded(String),
    /// A column to reconcile totals for is not among the loaded columns.
    SumColumnNotLoaded(String),
    /// The same column is listed twice in the columns to load.
    DuplicateColumn(String),
    /// The same column is listed twice in the sum columns.
    DuplicateSumColumn(String),
}

impl std::fmt::Display for PlanError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PlanError::ExistingTables(message) => f.write_str(message),
            PlanError::NoMonths => f.write_str("no months selected"),
            PlanError::DaysNeedDateColumn(c) => write!(
                f,
                "replacing single days needs a date column (--date-column); \
                 {c:?} holds YYYYMM months"
            ),
            PlanError::NoColumns => f.write_str("no columns to load"),
            PlanError::SumColumnNotLoaded(c) => write!(
                f,
                "sum column {c:?} is not in the columns to load; add it to the columns"
            ),
            PlanError::PeriodColumnNotLoaded(c) => write!(
                f,
                "period column {c:?} is not in the columns to load; add it to the columns"
            ),
            PlanError::DuplicateColumn(c) => {
                write!(
                    f,
                    "column {c:?} is listed more than once in the columns to load"
                )
            }
            PlanError::DuplicateSumColumn(c) => {
                write!(
                    f,
                    "column {c:?} is listed more than once in the sum columns"
                )
            }
        }
    }
}

impl std::error::Error for PlanError {}

/// The first name that appears twice. Quoted Snowflake identifiers are
/// case-sensitive, so names are compared exactly.
fn first_duplicate(names: &[String]) -> Option<&str> {
    let mut seen = std::collections::HashSet::new();
    names
        .iter()
        .find(|n| !seen.insert(n.as_str()))
        .map(String::as_str)
}

fn or_none(m: &MonthSet) -> String {
    if m.is_empty() {
        "(none)".into()
    } else {
        m.label()
    }
}

/// Build the replace plan: load `months` from the source files and delete
/// `months` plus `meta.cleared` from the target.
///
/// Only `months` are required to have rows in the source files; cleared
/// months are deleted without replacement. `meta` is recorded in the load
/// history table.
pub fn plan_replace(
    target: &ReplaceTarget,
    months: &MonthSet,
    meta: &LoadMeta,
) -> Result<ReplacePlan, PlanError> {
    plan_replace_impl(target, months, meta, None)
}

/// Plan a replace without DDL, using an empty work table reserved for this run.
pub fn plan_replace_existing(
    target: &ReplaceTarget,
    months: &MonthSet,
    meta: &LoadMeta,
    work_table: &str,
) -> Result<ReplacePlan, PlanError> {
    check_work_table(&target.table, work_table).map_err(PlanError::ExistingTables)?;
    check_work_table(&target.history_table, work_table).map_err(PlanError::ExistingTables)?;
    check_work_table(&target.table, &target.history_table).map_err(PlanError::ExistingTables)?;
    plan_replace_impl(target, months, meta, Some(work_table))
}

fn plan_replace_impl(
    target: &ReplaceTarget,
    months: &MonthSet,
    meta: &LoadMeta,
    work_table: Option<&str>,
) -> Result<ReplacePlan, PlanError> {
    let load_id = meta.load_id.as_str();
    let deleted = MonthSet::new(
        months
            .months()
            .iter()
            .copied()
            .chain(meta.cleared.iter().copied()),
    );
    if deleted.is_empty() {
        return Err(PlanError::NoMonths);
    }
    if target.columns.is_empty() {
        return Err(PlanError::NoColumns);
    }
    if let Some(c) = first_duplicate(&target.columns) {
        return Err(PlanError::DuplicateColumn(c.to_string()));
    }
    if let Some(c) = first_duplicate(&target.sum_columns) {
        return Err(PlanError::DuplicateSumColumn(c.to_string()));
    }
    let period_name = match &target.period_column {
        PeriodColumn::YearMonthText(c) | PeriodColumn::Date(c) => c,
    };
    if !target.columns.iter().any(|c| c == period_name) {
        return Err(PlanError::PeriodColumnNotLoaded(period_name.clone()));
    }
    if let Some(c) = target
        .sum_columns
        .iter()
        .find(|c| !target.columns.contains(c))
    {
        return Err(PlanError::SumColumnNotLoaded(c.clone()));
    }
    let table = quote_name(&target.table);
    let stage = work_table
        .map(quote_name)
        .unwrap_or_else(|| quote_name(&stage_table_name(&target.table, load_id)));
    let history = quote_name(&target.history_table);
    let cols = target
        .columns
        .iter()
        .map(|c| quote_ident(c))
        .collect::<Vec<_>>()
        .join(", ");
    let days = deleted.granularity() == Some(Granularity::Day);
    let (col, month_expr) = match &target.period_column {
        PeriodColumn::YearMonthText(c) if days => {
            return Err(PlanError::DaysNeedDateColumn(c.clone()));
        }
        PeriodColumn::YearMonthText(c) => (quote_ident(c), quote_ident(c)),
        PeriodColumn::Date(c) => {
            let q = quote_ident(c);
            let fmt = if days { "YYYYMMDD" } else { "YYYYMM" };
            (q.clone(), format!("TO_CHAR({q}, '{fmt}')"))
        }
    };
    let in_months = months_predicate(&target.period_column, &col, months);
    let in_deleted = months_predicate(&target.period_column, &col, &deleted);
    let month_list = months
        .months()
        .iter()
        .map(|m| format!("('{m}')"))
        .collect::<Vec<_>>()
        .join(", ");
    let label = quote_str(&or_none(months));
    let label_set = |ps: &[Period]| {
        if ps.is_empty() {
            "NULL".to_string()
        } else {
            quote_str(&MonthSet::new(ps.iter().copied()).label())
        }
    };
    let files = quote_str(&meta.source_files.join("\n"));
    let skipped = label_set(&meta.skipped);
    let cleared = label_set(&meta.cleared);
    let load_id_lit = quote_str(load_id);
    let table_lit = quote_str(&target.table);

    let has_input = !months.is_empty();
    let history_ddl = format!(
        "CREATE TABLE IF NOT EXISTS {history} (\n  \
         load_id VARCHAR NOT NULL,\n  \
         target_table VARCHAR NOT NULL,\n  \
         periods VARCHAR NOT NULL,\n  \
         skipped_periods VARCHAR,\n  \
         cleared_periods VARCHAR,\n  \
         source_files VARCHAR,\n  \
         source_hashes VARCHAR,\n  \
         fingerprint VARCHAR,\n  \
         row_count NUMBER NOT NULL,\n  \
         status VARCHAR NOT NULL DEFAULT 'success',\n  \
         error VARCHAR,\n  \
         loaded_at TIMESTAMP_TZ NOT NULL DEFAULT CURRENT_TIMESTAMP()\n)"
    );
    // Tables created by Hoppin 0.1.0 have no fingerprint column.
    let history_setup = if work_table.is_some() {
        vec![format!(
            "SELECT load_id, target_table, periods, skipped_periods, cleared_periods, source_files, source_hashes, fingerprint, row_count, status, error, loaded_at FROM {history} LIMIT 0"
        )]
    } else {
        vec![
            history_ddl,
            format!("ALTER TABLE {history} ADD COLUMN IF NOT EXISTS fingerprint VARCHAR"),
        ]
    };
    let key = |ms: &MonthSet| ms.months().iter().map(|m| m.key()).collect::<Vec<_>>();
    let record = HistoryRecord {
        history: history.clone(),
        values: format!("{load_id_lit}, {table_lit}, {label}, {skipped}, {cleared}, {files}"),
        stage: has_input.then(|| stage.clone()),
        load_id: load_id.to_string(),
        known_hashes: meta.source_hashes.clone(),
        fingerprint: LoadFingerprint {
            table: target.table.clone(),
            strategy: "period-replace".into(),
            period_column: match &target.period_column {
                PeriodColumn::YearMonthText(c) => format!("month-text:{c}"),
                PeriodColumn::Date(c) => format!("date:{c}"),
            },
            columns: target.columns.clone(),
            sum_columns: target.sum_columns.clone(),
            loaded: key(months),
            deleted: key(&deleted),
            files: meta
                .source_files
                .iter()
                .map(|f| (f.clone(), String::new()))
                .collect(),
            read_options: meta.read_options.clone(),
        },
    };
    // Skip only when the newest successful load into the target had exactly
    // this fingerprint: same months loaded and deleted, same columns, same
    // file contents and read settings. Any other load since then (even of
    // other months) makes the check fail, so a needed run is never skipped.
    let unchanged_check = record.fingerprint(None).map(|fp| {
        format!(
            "SELECT COUNT(*) FROM (\n  \
             SELECT fingerprint FROM {history}\n  \
             WHERE target_table = {table_lit} AND status = 'success'\n  \
             ORDER BY loaded_at DESC LIMIT 1\n) \
             WHERE fingerprint = {}",
            quote_str(&fp)
        )
    });
    let mut steps: Vec<Step> = history_setup.iter().cloned().map(Step::Sql).collect();
    if has_input {
        if work_table.is_some() {
            steps.push(Step::Sql(format!("SELECT {cols} FROM {table} LIMIT 0")));
            steps.push(Step::Sql(format!("SELECT {cols} FROM {stage} LIMIT 0")));
            steps.push(Step::Sql("BEGIN TRANSACTION".into()));
            steps.push(Step::ExpectZero {
                sql: format!("SELECT COUNT(*) FROM {stage}"),
                reason: "work table must be empty before the load".into(),
            });
        } else {
            steps.push(Step::Sql(format!(
                "CREATE OR REPLACE TEMPORARY TABLE {stage} LIKE {table}"
            )));
        }
        steps.extend([
            Step::LoadStage {
                stage_table: stage.clone(),
            },
            Step::ExpectZero {
                sql: format!(
                    "SELECT COUNT(*) FROM {stage} WHERE {col} IS NULL OR NOT ({in_months})"
                ),
                reason: "stage has rows outside the months being loaded, or with an empty period column \
                         (total lines of reports often have one: --skip-total-rows or \
                         --skip-rows leaves them out)"
                    .into(),
            },
            Step::ExpectZero {
                sql: format!(
                    "SELECT COUNT(*) FROM (VALUES {month_list}) AS m(ym)\n  \
                     WHERE m.ym NOT IN (SELECT DISTINCT {month_expr} FROM {stage})"
                ),
                reason: "a month being loaded has no rows in the source files".into(),
            },
        ]);
        steps.extend(target.sum_columns.iter().map(|c| Step::ExpectSourceTotal {
            column: c.clone(),
            sum_sql: format!("SELECT SUM({}) FROM {stage}", quote_ident(c)),
            reason: format!("total of {c} in the stage does not match the source files"),
        }));
        if let Some(max_percent) = target.max_change {
            let checks = change_checks(
                Dialect::Snowflake,
                &table,
                &stage,
                months,
                &target.sum_columns,
                quote_ident,
                |m| months_predicate(&target.period_column, &col, m),
            );
            steps.extend(checks.into_iter().map(Step::CompareExisting));
            steps.push(Step::EnforceMaxChange { max_percent });
        }
    }
    if work_table.is_none() || !has_input {
        steps.push(Step::Sql("BEGIN TRANSACTION".into()));
    }
    steps.push(Step::Sql(format!("DELETE FROM {table} WHERE {in_deleted}")));
    if has_input {
        steps.push(Step::Sql(format!(
            "INSERT INTO {table} ({cols})\n  SELECT {cols} FROM {stage}"
        )));
        // Reconcile inside the transaction, so a mismatch rolls back.
        steps.push(Step::ExpectZero {
            sql: format!(
                "SELECT (SELECT COUNT(*) FROM {table} WHERE {in_months})\n  \
                 - (SELECT COUNT(*) FROM {stage})"
            ),
            reason: "row count in the target does not match the source files".into(),
        });
        for c in &target.sum_columns {
            let q = quote_ident(c);
            steps.push(Step::ExpectZero {
                sql: format!(
                    "SELECT IFF(EQUAL_NULL((SELECT SUM({q}) FROM {table} WHERE {in_months}),\n  \
                     (SELECT SUM({q}) FROM {stage})), 0, 1)"
                ),
                reason: format!("total of {c} in the target does not match the source files"),
            });
        }
    }
    steps.push(Step::RecordLoad);
    if has_input && work_table.is_some() {
        steps.push(Step::Sql(format!("DELETE FROM {stage}")));
    }
    steps.push(Step::Sql("COMMIT".into()));
    if has_input && work_table.is_none() {
        steps.push(Step::Sql(format!("DROP TABLE IF EXISTS {stage}")));
    }
    Ok(ReplacePlan {
        months: months.clone(),
        deleted,
        steps,
        record,
        history_setup,
        unchanged_check,
    })
}

/// `WHERE` predicate matching the selected months.
fn months_predicate(kind: &PeriodColumn, col: &str, months: &MonthSet) -> String {
    match kind {
        PeriodColumn::YearMonthText(_) => {
            let list: Vec<String> = months.months().iter().map(|m| format!("'{m}'")).collect();
            if list.len() == 1 {
                format!("{col} = {}", list[0])
            } else {
                format!("{col} IN ({})", list.join(", "))
            }
        }
        PeriodColumn::Date(_) => {
            // Half-open date ranges keep partition pruning working.
            let parts: Vec<String> = months
                .ranges()
                .iter()
                .map(|(first, last)| {
                    let (y0, m0, d0) = first.start_date();
                    let (y1, m1, d1) = last.end_exclusive_date();
                    format!(
                        "({col} >= '{y0:04}-{m0:02}-{d0:02}' AND {col} < '{y1:04}-{m1:02}-{d1:02}')"
                    )
                })
                .collect();
            if parts.len() == 1 {
                parts[0]
                    .trim_start_matches('(')
                    .trim_end_matches(')')
                    .to_string()
            } else {
                parts.join(" OR ")
            }
        }
    }
}

/// Stage table name: same database and schema as the target.
/// Validate precreated work table names before running any write.
pub fn check_work_table(target: &str, work: &str) -> Result<(), String> {
    let qualified = |name: &str| {
        name.split('.').count() == 3
            && name
                .split('.')
                .all(|part| !part.is_empty() && !part.chars().any(char::is_control))
    };
    if !qualified(target) || !qualified(work) || target.eq_ignore_ascii_case(work) {
        return Err(
            "the target and work table must be distinct fully qualified Snowflake tables".into(),
        );
    }
    Ok(())
}

fn stage_table_name(table: &str, load_id: &str) -> String {
    let safe: String = load_id
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    match table.rsplit_once('.') {
        Some((prefix, name)) => format!("{prefix}.HOPPIN_STAGE_{name}_{safe}"),
        None => format!("HOPPIN_STAGE_{table}_{safe}"),
    }
}

/// Quote one identifier (`売上明細` -> `"売上明細"`).
pub fn quote_ident(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

/// Quote a possibly qualified name, part by part.
pub fn quote_name(name: &str) -> String {
    name.split('.')
        .map(quote_ident)
        .collect::<Vec<_>>()
        .join(".")
}

/// Quote a string literal.
pub fn quote_str(s: &str) -> String {
    format!("'{}'", s.replace('\\', "\\\\").replace('\'', "''"))
}

/// Convenience: a single month or year.
pub fn plan_replace_period(
    target: &ReplaceTarget,
    period: Period,
    meta: &LoadMeta,
) -> Result<ReplacePlan, PlanError> {
    plan_replace(target, &period.into(), meta)
}

#[cfg(test)]
#[path = "../tests/unit/replace_tests.rs"]
mod tests;
