//! Load plans: period replace ("洗い替え") and append.

use super::Dialect;
use super::change::{ChangeCheck, change_checks};
use crate::fingerprint::LoadFingerprint;
use crate::{Granularity, MonthSet, Period};

/// The load fingerprint (`--skip-unchanged`), when every file hash is known.
fn fingerprint(
    target: &Target,
    strategy: &str,
    period_column: String,
    loaded: &MonthSet,
    deleted: &MonthSet,
    meta: &LoadMeta,
) -> Option<String> {
    if !meta.source_files.is_empty() && meta.source_hashes.len() != meta.source_files.len() {
        return None;
    }
    let key = |m: &MonthSet| m.months().iter().map(|p| p.key()).collect::<Vec<_>>();
    Some(
        LoadFingerprint {
            table: target.table.clone(),
            strategy: strategy.into(),
            period_column,
            columns: target.columns.clone(),
            sum_columns: target.sum_columns.clone(),
            loaded: key(loaded),
            deleted: key(deleted),
            files: meta
                .source_files
                .iter()
                .cloned()
                .zip(meta.source_hashes.iter().cloned())
                .collect(),
            read_options: meta.read_options.clone(),
        }
        .digest(),
    )
}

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

const HISTORY_COLS: &str = "load_id, target_table, periods, skipped_periods, cleared_periods, source_files, source_hashes, \
     fingerprint, row_count";

/// A load plan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    pub dialect: Dialect,
    pub load_id: String,
    /// Months loaded from the source (empty for append).
    pub months: MonthSet,
    /// Months deleted from the target (empty for append).
    pub deleted: MonthSet,
    pub steps: Vec<Step>,
    /// Records a failed run in the load history.
    pub failure_record: FailureRecord,
    /// `CREATE TABLE IF NOT EXISTS` for the history table.
    pub history_ddl: String,
    /// Period replace with file hashes: returns 1 when the newest successful
    /// load into the target replaced the same months from files with the
    /// same contents (`--skip-unchanged`).
    pub unchanged_check: Option<String>,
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
                or_none(&self.months),
                or_none(&self.deleted)
            )
        };
        for step in &self.steps {
            match step {
                Step::Sql(sql) | Step::Begin(sql) => out.push_str(&format!("{sql};\n")),
                Step::Commit => out.push_str("COMMIT;\n"),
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

fn or_none(m: &MonthSet) -> String {
    if m.is_empty() {
        "(none)".into()
    } else {
        m.label()
    }
}

/// Shared parts of both plans.
struct Common {
    table: String,
    stage: String,
    history: String,
    cols: String,
    table_lit: String,
    load_id_lit: String,
    files: String,
}

fn common(d: Dialect, target: &Target, meta: &LoadMeta) -> Result<Common, PlanError> {
    if target.columns.is_empty() {
        return Err(PlanError::NoColumns);
    }
    for name in target
        .columns
        .iter()
        .chain(target.sum_columns.iter())
        .chain([&target.table, &target.history_table])
    {
        if name.is_empty() || name.contains('\0') {
            return Err(PlanError::BadName(name.clone()));
        }
    }
    for list in [&target.columns, &target.sum_columns] {
        if let Some((_, c)) = list
            .iter()
            .enumerate()
            .find(|(i, c)| list[..*i].contains(c))
        {
            return Err(PlanError::DuplicateColumn(c.clone()));
        }
    }
    if let Some(c) = target
        .sum_columns
        .iter()
        .find(|c| !target.columns.contains(c))
    {
        return Err(PlanError::SumColumnNotLoaded(c.clone()));
    }
    Ok(Common {
        table: d.quote_name(&target.table),
        stage: stage_table_name(d, &target.table, &meta.load_id),
        history: d.quote_name(&target.history_table),
        cols: target
            .columns
            .iter()
            .map(|c| d.quote_ident(c))
            .collect::<Vec<_>>()
            .join(", "),
        table_lit: d.quote_str(&target.table),
        load_id_lit: d.quote_str(&meta.load_id),
        // Two values: file names, then their hashes (NULL when unknown).
        files: format!(
            "{}, {}",
            d.quote_str(&meta.source_files.join("\n")),
            if meta.source_hashes.is_empty() {
                "NULL".to_string()
            } else {
                d.quote_str(&meta.source_hashes.join("\n"))
            }
        ),
    })
}

/// Source total checks for the stage, one per sum column.
fn source_total_checks(d: Dialect, target: &Target, stage: &str) -> Vec<Step> {
    target
        .sum_columns
        .iter()
        .map(|c| Step::ExpectSourceTotal {
            column: c.clone(),
            sum_sql: format!("SELECT SUM({}) FROM {stage}", d.quote_ident(c)),
            reason: format!("total of {c} in the stage does not match the source files"),
        })
        .collect()
}

/// Checks that only MySQL / MariaDB need: the target must be InnoDB, or
/// `ROLLBACK` would not undo the delete.
fn engine_check(d: Dialect, table: &str) -> Option<Step> {
    if !d.is_mysql_family() {
        return None;
    }
    let (schema, name) = match table.rsplit_once('.') {
        Some((db, t)) => (d.quote_str(db), d.quote_str(t)),
        None => ("DATABASE()".to_string(), d.quote_str(table)),
    };
    Some(Step::ExpectZero {
        sql: format!(
            "SELECT COUNT(*) FROM information_schema.TABLES\n  \
             WHERE TABLE_SCHEMA = {schema} AND TABLE_NAME = {name}\n  \
             AND ENGINE IS NOT NULL AND ENGINE <> 'InnoDB'"
        ),
        reason: "the target table is not InnoDB, so a failed load could not be rolled back".into(),
    })
}

/// Build a period replace plan: load `months` from the source and delete
/// `months` plus `meta.cleared` from the target, in one transaction.
///
/// Only `months` must have rows in the source; cleared months are deleted
/// without replacement.
pub fn plan_replace(
    dialect: Dialect,
    target: &Target,
    period_column: &PeriodColumn,
    months: &MonthSet,
    meta: &LoadMeta,
) -> Result<Plan, PlanError> {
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
    let c = common(dialect, target, meta)?;
    let d = dialect;
    if !target.columns.iter().any(|x| x == period_column.name()) {
        return Err(PlanError::PeriodColumnNotLoaded(
            period_column.name().to_string(),
        ));
    }
    let days = deleted.granularity() == Some(Granularity::Day);
    if days && let PeriodColumn::YearMonthText(c) = period_column {
        return Err(PlanError::DaysNeedDateColumn(c.clone()));
    }
    let col = d.quote_ident(period_column.name());
    let month_expr = match period_column {
        PeriodColumn::YearMonthText(_) => d.year_month_of_text(&col),
        PeriodColumn::Date(_) if days => d.date_text_of_date(&col),
        PeriodColumn::Date(_) => d.year_month_of_date(&col),
    };
    let in_months = months_predicate(d, period_column, &col, months);
    let in_deleted = months_predicate(d, period_column, &col, &deleted);
    let label_set = |ps: &[Period]| {
        if ps.is_empty() {
            "NULL".to_string()
        } else {
            d.quote_str(&MonthSet::new(ps.iter().copied()).label())
        }
    };
    let label = d.quote_str(&or_none(months));
    let skipped = label_set(&meta.skipped);
    let cleared = label_set(&meta.cleared);
    let Common {
        table,
        stage,
        history,
        cols,
        table_lit,
        load_id_lit,
        files,
        ..
    } = &c;

    let has_input = !months.is_empty();
    let fp = fingerprint(
        target,
        "period-replace",
        match period_column {
            PeriodColumn::YearMonthText(c) => format!("month-text:{c}"),
            PeriodColumn::Date(c) => format!("date:{c}"),
        },
        months,
        &deleted,
        meta,
    );
    // Any other load since (even of other months) changes the newest row, so
    // a needed run is never skipped.
    let unchanged_check = fp
        .as_ref()
        .filter(|_| !meta.source_files.is_empty())
        .map(|fp| {
            format!(
                "SELECT COUNT(*) FROM (\n  {}\n) last_load \
             WHERE fingerprint = {}",
                d.select_first(
                    "fingerprint",
                    &format!(
                        "FROM {history}\n  \
                         WHERE target_table = {table_lit} AND status = 'success'\n  \
                         ORDER BY loaded_at DESC"
                    )
                ),
                d.quote_str(fp)
            )
        });
    let files = &format!(
        "{files}, {}",
        fp.as_ref().map_or("NULL".into(), |f| d.quote_str(f))
    );
    let mut steps = vec![Step::Sql(d.create_history(history))];
    steps.extend(engine_check(d, &target.table));
    if has_input {
        let month_list: Vec<String> = months.months().iter().map(|m| m.to_string()).collect();
        steps.extend([
            Step::Sql(d.drop_stage(stage)),
            Step::Sql(d.create_stage(stage, table)),
            Step::LoadStage {
                stage: stage.clone(),
                columns: target.columns.clone(),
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
                    "SELECT COUNT(*) FROM {}\n  \
                     WHERE m.ym NOT IN (SELECT DISTINCT {month_expr} FROM {stage} WHERE {col} IS NOT NULL)",
                    d.text_list_table(&month_list)
                ),
                reason: "a month being loaded has no rows in the source".into(),
            },
        ]);
        steps.extend(source_total_checks(d, target, stage));
        if let Some(max_percent) = target.max_change {
            let checks = change_checks(
                d,
                table,
                stage,
                months,
                &target.sum_columns,
                |c| d.quote_ident(c),
                |m| months_predicate(d, period_column, &col, m),
            );
            steps.extend(checks.into_iter().map(Step::CompareExisting));
            steps.push(Step::EnforceMaxChange { max_percent });
        }
    }
    steps.push(Step::Begin(d.begin().to_string()));
    steps.push(Step::Sql(format!("DELETE FROM {table} WHERE {in_deleted}")));
    if has_input {
        steps.push(Step::Sql(format!(
            "INSERT INTO {table} ({cols})\n  SELECT {cols} FROM {stage}"
        )));
        // Reconcile inside the transaction, so a mismatch rolls back.
        steps.push(Step::ExpectZero {
            sql: format!(
                "SELECT (SELECT COUNT(*) FROM {table} WHERE {in_months})\n  \
                 - (SELECT COUNT(*) FROM {stage}){}",
                d.from_dual()
            ),
            reason: "row count in the target does not match the source".into(),
        });
        for s in &target.sum_columns {
            let q = d.quote_ident(s);
            steps.push(Step::ExpectZero {
                sql: d.zero_if_equal(
                    &format!("(SELECT SUM({q}) FROM {table} WHERE {in_months})"),
                    &format!("(SELECT SUM({q}) FROM {stage})"),
                ),
                reason: format!("total of {s} in the target does not match the source"),
            });
        }
        steps.push(Step::Sql(format!(
            "INSERT INTO {history} ({HISTORY_COLS})\n  \
             SELECT {load_id_lit}, {table_lit}, {label}, {skipped}, {cleared}, {files}, COUNT(*) FROM {stage}"
        )));
    } else {
        steps.push(Step::Sql(format!(
            "INSERT INTO {history} ({HISTORY_COLS})\n  \
             VALUES ({load_id_lit}, {table_lit}, {label}, {skipped}, {cleared}, {files}, 0)"
        )));
    }
    steps.push(Step::Commit);
    if has_input {
        steps.push(Step::Sql(d.drop_stage(stage)));
    }
    let failure_record = FailureRecord {
        dialect: d,
        history: history.clone(),
        values: format!("{load_id_lit}, {table_lit}, {label}, {skipped}, {cleared}, {files}"),
    };
    Ok(Plan {
        dialect: d,
        load_id: meta.load_id.clone(),
        months: months.clone(),
        deleted,
        steps,
        failure_record,
        history_ddl: d.create_history(history),
        unchanged_check,
    })
}

/// Build an append plan: insert every source row, in one transaction with
/// its history row. Nothing is deleted.
pub fn plan_append(dialect: Dialect, target: &Target, meta: &LoadMeta) -> Result<Plan, PlanError> {
    let c = common(dialect, target, meta)?;
    let d = dialect;
    let Common {
        table,
        stage,
        history,
        cols,
        table_lit,
        load_id_lit,
        files,
        ..
    } = &c;
    let empty = MonthSet::new([]);
    let fp = fingerprint(target, "append", String::new(), &empty, &empty, meta);
    let files = &format!(
        "{files}, {}",
        fp.as_ref().map_or("NULL".into(), |f| d.quote_str(f))
    );
    let mut steps = vec![Step::Sql(d.create_history(history))];
    steps.extend(engine_check(d, &target.table));
    steps.extend([
        Step::Sql(d.drop_stage(stage)),
        Step::Sql(d.create_stage(stage, table)),
        Step::LoadStage {
            stage: stage.clone(),
            columns: target.columns.clone(),
        },
    ]);
    steps.extend(source_total_checks(d, target, stage));
    steps.extend([
        Step::Begin(d.begin().to_string()),
        Step::Sql(format!(
            "INSERT INTO {table} ({cols})\n  SELECT {cols} FROM {stage}"
        )),
        Step::Sql(format!(
            "INSERT INTO {history} ({HISTORY_COLS})\n  \
             SELECT {load_id_lit}, {table_lit}, '(append)', NULL, NULL, {files}, COUNT(*) FROM {stage}"
        )),
        Step::Commit,
        Step::Sql(d.drop_stage(stage)),
    ]);
    let failure_record = FailureRecord {
        dialect: d,
        history: history.clone(),
        values: format!("{load_id_lit}, {table_lit}, '(append)', NULL, NULL, {files}"),
    };
    Ok(Plan {
        dialect: d,
        load_id: meta.load_id.clone(),
        months: MonthSet::new([]),
        deleted: MonthSet::new([]),
        steps,
        failure_record,
        history_ddl: d.create_history(history),
        unchanged_check: None,
    })
}

/// Build a direct append plan: open the transaction, then insert the
/// source rows straight into the target (no stage table) and record the
/// history row. A failure rolls back, so the target keeps its rows; the
/// target is locked for the length of the load instead of only for the
/// final copy. About twice as fast as [`plan_append`] for large loads.
/// Source total checks need a stage, so `target.sum_columns` must be empty.
pub fn plan_append_direct(
    dialect: Dialect,
    target: &Target,
    meta: &LoadMeta,
    truncate: bool,
) -> Result<Plan, PlanError> {
    if let Some(c) = target.sum_columns.first() {
        return Err(PlanError::SumColumnNeedsStage(c.clone()));
    }
    let mut plan = plan_append(dialect, target, meta)?;
    let d = dialect;
    let table = d.quote_name(&target.table);
    let history_head = plan
        .steps
        .iter()
        .find_map(|s| match s {
            Step::Sql(q) if q.contains("'(append)'") => q.split_once(", COUNT(*) FROM "),
            _ => None,
        })
        .map(|(head, _)| format!("{head}, "))
        .expect("the append plan records a history row");
    let mut steps = vec![Step::Sql(plan.history_ddl.clone())];
    steps.extend(engine_check(d, &target.table));
    steps.push(Step::Begin(d.begin().to_string()));
    if truncate {
        steps.push(Step::Sql(format!("DELETE FROM {table}")));
    }
    steps.extend([
        Step::LoadStage {
            stage: table,
            columns: target.columns.clone(),
        },
        Step::SqlWithRows(history_head),
        Step::Commit,
    ]);
    plan.steps = steps;
    Ok(plan)
}

/// How [`plan_merge`] writes the source rows, matched to the target by key
/// columns (compared with `=`, so a row with an empty key matches nothing,
/// as in Apache Hop).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MergeMode {
    /// Update the rows whose key exists, insert the others.
    Upsert,
    /// Update the rows whose key exists; a source row with no match stops
    /// the load before anything is changed.
    Update,
    /// Delete the rows whose key is in the source.
    Delete,
    /// Insert the rows whose key is not in the table yet and leave the
    /// existing ones as they are (MySQL `INSERT IGNORE`, Hop bulk loader
    /// `IGNORE`).
    InsertNew,
}

impl MergeMode {
    pub fn name(self) -> &'static str {
        match self {
            MergeMode::Upsert => "upsert",
            MergeMode::Update => "update",
            MergeMode::Delete => "delete",
            MergeMode::InsertNew => "insert-new",
        }
    }
}

/// Build an upsert / update / delete plan: load the source into a stage
/// table, check that no key appears twice there, then change the target in
/// one transaction with its history row. `update` lists the columns to
/// overwrite on a match (empty: every loaded column but the keys).
pub fn plan_merge(
    dialect: Dialect,
    target: &Target,
    meta: &LoadMeta,
    mode: MergeMode,
    keys: &[String],
    update: &[String],
) -> Result<Plan, PlanError> {
    plan_merge_inner(dialect, target, meta, mode, keys, update, None)
}

/// Like `plan_merge`, but avoid UPDATE when every loaded non-key value is
/// identical. Used by replaying lookback windows to avoid no-op triggers.
pub fn plan_merge_changed(
    dialect: Dialect,
    target: &Target,
    meta: &LoadMeta,
    mode: MergeMode,
    keys: &[String],
    update: &[String],
    numeric_columns: &[String],
) -> Result<Plan, String> {
    if !matches!(
        dialect,
        Dialect::Sqlite | Dialect::Postgres | Dialect::MySql
    ) {
        return Err("change-only upsert is not supported by this database".into());
    }
    plan_merge_inner(
        dialect,
        target,
        meta,
        mode,
        keys,
        update,
        Some(numeric_columns),
    )
    .map_err(|e| e.to_string())
}

fn plan_merge_inner(
    dialect: Dialect,
    target: &Target,
    meta: &LoadMeta,
    mode: MergeMode,
    keys: &[String],
    update: &[String],
    numeric_columns: Option<&[String]>,
) -> Result<Plan, PlanError> {
    let skip_unchanged = numeric_columns.is_some();
    if keys.is_empty() {
        return Err(PlanError::NoKeys);
    }
    for c in keys.iter().chain(update) {
        if !target.columns.contains(c) {
            return Err(PlanError::KeyNotLoaded(c.clone()));
        }
    }
    let mut plan = plan_append(dialect, target, meta)?;
    let d = dialect;
    let c = common(d, target, meta)?;
    let (table, stage) = (&c.table, &c.stage);
    let q = |x: &String| d.quote_ident(x);
    let on = keys
        .iter()
        .map(|k| {
            let name = q(k);
            if numeric_columns.is_some_and(|columns| !columns.contains(k)) {
                match d {
                    Dialect::Sqlite => format!("CAST(t.{name} AS BLOB) = CAST(s.{name} AS BLOB)"),
                    Dialect::Postgres => format!("CAST(t.{name} AS TEXT) COLLATE \"C\" = CAST(s.{name} AS TEXT) COLLATE \"C\""),
                    Dialect::MySql => format!("CAST(t.{name} AS BINARY) = CAST(s.{name} AS BINARY)"),
                    _ => unreachable!("checked change detection dialect"),
                }
            } else { format!("t.{name} = s.{name}") }
        })
        .collect::<Vec<_>>()
        .join(" AND ");
    let key_list = keys
        .iter()
        .map(|key| {
            let name = q(key);
            if numeric_columns.is_some_and(|columns| !columns.contains(key)) {
                match d {
                    Dialect::Sqlite => format!("CAST({name} AS BLOB)"),
                    Dialect::Postgres => format!("CAST({name} AS TEXT) COLLATE \"C\""),
                    Dialect::MySql => format!("CAST({name} AS BINARY)"),
                    _ => unreachable!("checked change detection dialect"),
                }
            } else {
                name
            }
        })
        .collect::<Vec<_>>()
        .join(", ");
    let set_cols: Vec<&String> = if update.is_empty() {
        target
            .columns
            .iter()
            .filter(|c| !keys.contains(c))
            .collect()
    } else {
        update.iter().collect()
    };
    let difference = if skip_unchanged {
        set_cols.iter().map(|column| {
            let name = q(column);
            let numeric = numeric_columns.is_some_and(|columns| columns.contains(column));
            match d {
                Dialect::Sqlite => format!("(typeof(t.{name}) <> typeof(s.{name}) OR CASE WHEN typeof(t.{name}) IN ('integer','real') THEN t.{name} IS NOT s.{name} ELSE CAST(t.{name} AS BLOB) IS NOT CAST(s.{name} AS BLOB) END)"),
                Dialect::Postgres if numeric => format!("t.{name} IS DISTINCT FROM s.{name}"),
                Dialect::Postgres => format!("CAST(t.{name} AS TEXT) COLLATE \"C\" IS DISTINCT FROM CAST(s.{name} AS TEXT) COLLATE \"C\""),
                Dialect::MySql if numeric => format!("NOT (t.{name} <=> s.{name})"),
                Dialect::MySql => format!("NOT (CAST(t.{name} AS BINARY) <=> CAST(s.{name} AS BINARY))"),
                _ => unreachable!("checked change detection dialect"),
            }
        }).collect::<Vec<_>>().join(" OR ")
    } else {
        String::new()
    };
    let mut writes = Vec::new();
    if matches!(mode, MergeMode::Upsert | MergeMode::Update) && !set_cols.is_empty() {
        writes.push(if d.is_mysql_family() {
            let set = set_cols
                .iter()
                .map(|c| format!("t.{} = s.{}", q(c), q(c)))
                .collect::<Vec<_>>()
                .join(", ");
            let condition = if skip_unchanged { format!(" WHERE ({difference})") } else { String::new() };
            format!("UPDATE {table} t JOIN {stage} s ON {on}\n  SET {set}{condition}")
        } else if d == Dialect::SqlServer {
            let set = set_cols
                .iter()
                .map(|c| format!("t.{} = s.{}", q(c), q(c)))
                .collect::<Vec<_>>()
                .join(", ");
            format!("UPDATE t SET {set}\n  FROM {table} t JOIN {stage} s ON {on}")
        } else if d == Dialect::Oracle {
            let set = set_cols
                .iter()
                .map(|c| format!("t.{} = s.{}", q(c), q(c)))
                .collect::<Vec<_>>()
                .join(", ");
            format!(
                "MERGE INTO {table} t USING {stage} s ON ({on})\n  WHEN MATCHED THEN UPDATE SET {set}"
            )
        } else {
            let set = set_cols
                .iter()
                .map(|c| format!("{} = s.{}", q(c), q(c)))
                .collect::<Vec<_>>()
                .join(", ");
            // SQLite needs AS for an UPDATE/DELETE alias.
            let condition = if skip_unchanged { format!(" AND ({difference})") } else { String::new() };
            format!("UPDATE {table} AS t SET {set}\n  FROM {stage} AS s WHERE {on}{condition}")
        });
    }
    if matches!(mode, MergeMode::Upsert | MergeMode::InsertNew) {
        let s_cols = target
            .columns
            .iter()
            .map(|c| format!("s.{}", q(c)))
            .collect::<Vec<_>>()
            .join(", ");
        writes.push(format!(
            "INSERT INTO {table} ({})\n  SELECT {s_cols} FROM {stage} s\n  \
             WHERE NOT EXISTS (SELECT 1 FROM {table} t WHERE {on})",
            c.cols
        ));
    }
    if mode == MergeMode::Delete {
        writes.push(if d.is_mysql_family() || d == Dialect::SqlServer {
            format!("DELETE t FROM {table} t JOIN {stage} s ON {on}")
        } else if d == Dialect::Oracle {
            // Oracle rejects AS before a table alias.
            format!("DELETE FROM {table} t\n  WHERE EXISTS (SELECT 1 FROM {stage} s WHERE {on})")
        } else {
            format!(
                "DELETE FROM {table} AS t\n  WHERE EXISTS (SELECT 1 FROM {stage} AS s WHERE {on})"
            )
        });
    }
    let mut checks = vec![Step::ExpectZero {
        sql: format!(
            "SELECT COUNT(*) FROM (SELECT {key_list} FROM {stage}\n  \
             GROUP BY {key_list} HAVING COUNT(*) > 1) dup"
        ),
        reason: format!(
            "the source has the same key ({}) more than once; remove the duplicates \
             (for example with a unique step) so each row changes one target row",
            keys.join(", ")
        ),
    }];
    if mode == MergeMode::Update {
        checks.push(Step::ExpectZero {
            sql: format!(
                "SELECT COUNT(*) FROM {stage} s\n  \
                 WHERE NOT EXISTS (SELECT 1 FROM {table} t WHERE {on})"
            ),
            reason: format!(
                "source rows have no matching key ({}) in {}; use mode = \"upsert\" to add them",
                keys.join(", "),
                target.table
            ),
        });
    }
    // Swap the append plan's insert for the writes and the checks; its
    // history row says which mode ran.
    let begin = plan
        .steps
        .iter()
        .position(|s| matches!(s, Step::Begin(_)))
        .expect("an append plan opens a transaction");
    let insert = begin + 1;
    plan.steps.remove(insert);
    for (i, w) in writes.into_iter().enumerate() {
        plan.steps.insert(insert + i, Step::Sql(w));
    }
    for (i, check) in checks.into_iter().enumerate() {
        plan.steps.insert(begin + i, check);
    }
    let label = format!("'({})'", mode.name());
    for step in &mut plan.steps {
        if let Step::Sql(q) = step
            && q.contains("'(append)'")
        {
            *q = q.replacen("'(append)'", &label, 1);
        }
    }
    plan.failure_record.values = plan.failure_record.values.replacen("'(append)'", &label, 1);
    Ok(plan)
}

/// `WHERE` predicate matching the selected months.
fn months_predicate(d: Dialect, kind: &PeriodColumn, col: &str, months: &MonthSet) -> String {
    match kind {
        PeriodColumn::YearMonthText(_) => {
            let list: Vec<String> = months
                .months()
                .iter()
                .map(|m| d.quote_str(&m.to_string()))
                .collect();
            if list.len() == 1 {
                format!("{col} = {}", list[0])
            } else {
                format!("{col} IN ({})", list.join(", "))
            }
        }
        PeriodColumn::Date(_) => {
            // Half-open date ranges keep index use and partition pruning.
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
                parts[0][1..parts[0].len() - 1].to_string()
            } else {
                parts.join(" OR ")
            }
        }
    }
}

/// Stage table name (quoted).
///
/// PostgreSQL keeps temporary tables in their own schema, so the name is not
/// qualified; MySQL / MariaDB put it in the target's database. Identifier
/// length limits are small (63 bytes / 64 characters) and Japanese names
/// take 3 bytes per character, so the name is a short hash of the target
/// and the run id.
fn stage_table_name(d: Dialect, table: &str, load_id: &str) -> String {
    if d == Dialect::Snowflake {
        let safe: String = load_id
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
            .collect();
        return d.quote_name(&match table.rsplit_once('.') {
            Some((prefix, name)) => format!("{prefix}.HOPPIN_STAGE_{name}_{safe}"),
            None => format!("HOPPIN_STAGE_{table}_{safe}"),
        });
    }
    let name = format!(
        "hoppin_stage_{:016x}",
        fnv1a(&format!("{table}\0{load_id}"))
    );
    match (d, table.rsplit_once('.')) {
        (Dialect::MySql | Dialect::MariaDb, Some((db, _))) => {
            format!("{}.{}", d.quote_name(db), d.quote_ident(&name))
        }
        // A `#` name is a temporary table, dropped with the session.
        (Dialect::SqlServer, _) => d.quote_ident(&format!("#{name}")),
        _ => d.quote_ident(&name),
    }
}

fn fnv1a(s: &str) -> u64 {
    s.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::PeriodSpec;

    fn target(table: &str) -> Target {
        Target {
            table: table.into(),
            columns: vec!["対象月".into(), "売上日".into(), "金額".into()],
            history_table: "hoppin_load_history".into(),
            sum_columns: vec!["金額".into()],
            max_change: None,
        }
    }

    fn meta() -> LoadMeta {
        LoadMeta {
            load_id: "run-1".into(),
            source_files: vec![r"C:\data\売上明細表_202611.xlsx".into()],
            ..LoadMeta::default()
        }
    }

    fn position(plan: &Plan, f: impl Fn(&Step) -> bool) -> usize {
        plan.steps.iter().position(f).unwrap()
    }

    #[test]
    fn change_only_upsert_is_opt_in_and_null_safe() {
        let keys = vec!["対象月".to_string()];
        for (dialect, expected) in [
            (Dialect::Sqlite, "typeof(t."),
            (Dialect::Postgres, "IS DISTINCT FROM"),
            (Dialect::MySql, "<=>"),
        ] {
            let changed = plan_merge_changed(
                dialect,
                &target("sales"),
                &meta(),
                MergeMode::Upsert,
                &keys,
                &[],
                &["金額".to_string()],
            )
            .unwrap();
            let ordinary = plan_merge(
                dialect,
                &target("sales"),
                &meta(),
                MergeMode::Upsert,
                &keys,
                &[],
            )
            .unwrap();
            assert!(changed.to_sql_script().contains(expected), "{dialect:?}");
            assert!(!ordinary.to_sql_script().contains(expected), "{dialect:?}");
        }
        assert!(
            plan_merge_changed(
                Dialect::Oracle,
                &target("sales"),
                &meta(),
                MergeMode::Upsert,
                &keys,
                &[],
                &["金額".to_string()]
            )
            .is_err()
        );
    }

    #[test]
    fn postgres_month_text() {
        let p = Period::parse("202611").unwrap();
        let plan = plan_replace(
            Dialect::Postgres,
            &target("会計.売上明細"),
            &PeriodColumn::YearMonthText("対象月".into()),
            &p.into(),
            &meta(),
        )
        .unwrap();
        let script = plan.to_sql_script();
        assert!(script.contains(r#"DELETE FROM "会計"."売上明細" WHERE "対象月" = '202611';"#));
        assert!(script.contains(r#"CAST("対象月" AS TEXT)"#));
        assert!(script.contains("BEGIN;\n"));
        // Temporary tables are not schema-qualified in PostgreSQL.
        assert!(script.contains(r#"CREATE TEMPORARY TABLE "hoppin_stage_"#));
        assert!(script.contains(r#"(LIKE "会計"."売上明細")"#));
        // PostgreSQL literals keep backslashes as they are.
        assert!(script.contains(r"'C:\data\売上明細表_202611.xlsx'"));
        assert!(script.contains("IS NOT DISTINCT FROM"));
        // Load and checks before the transaction, reconciliation inside.
        let load = position(&plan, |s| matches!(s, Step::LoadStage { .. }));
        let begin = position(&plan, |s| matches!(s, Step::Begin(_)));
        let commit = position(&plan, |s| matches!(s, Step::Commit));
        let checks: Vec<usize> = plan
            .steps
            .iter()
            .enumerate()
            .filter(|(_, s)| matches!(s, Step::ExpectZero { .. }))
            .map(|(i, _)| i)
            .collect();
        assert_eq!(checks.len(), 4);
        assert!(checks[..2].iter().all(|&i| load < i && i < begin));
        assert!(checks[2..].iter().all(|&i| begin < i && i < commit));
    }

    #[test]
    fn single_days_on_a_date_column() {
        let days = PeriodSpec::parse("today,yesterday")
            .unwrap()
            .resolve_on((2027, 1, 1));
        for (d, text) in [
            (Dialect::Postgres, "to_char(\"売上日\", 'YYYYMMDD')"),
            (Dialect::MySql, "DATE_FORMAT(`売上日`, '%Y%m%d')"),
            (Dialect::Sqlite, "strftime('%Y%m%d', \"売上日\")"),
            (Dialect::Snowflake, "TO_CHAR(\"売上日\", 'YYYYMMDD')"),
        ] {
            let plan = plan_replace(
                d,
                &target("sales.売上明細"),
                &PeriodColumn::Date("売上日".into()),
                &days,
                &meta(),
            )
            .unwrap();
            let script = plan.to_sql_script();
            let q = |c: &str| d.quote_ident(c);
            assert!(
                script.contains(&format!(
                    "{c} >= '2026-12-31' AND {c} < '2027-01-02'",
                    c = q("売上日")
                )),
                "{d:?}: {script}"
            );
            assert!(script.contains(text), "{d:?}: {script}");
            assert!(script.contains("'20261231'") && script.contains("'20270101'"));
        }
        // A YYYYMM text column cannot hold single days.
        let e = plan_replace(
            Dialect::Postgres,
            &target("sales.売上明細"),
            &PeriodColumn::YearMonthText("対象月".into()),
            &days,
            &meta(),
        )
        .unwrap_err();
        assert!(matches!(e, PlanError::DaysNeedDateColumn(_)));
    }

    #[test]
    fn mysql_date_column_and_engine_check() {
        let months = PeriodSpec::parse("202611,202612,202603")
            .unwrap()
            .resolve((2026, 1));
        let plan = plan_replace(
            Dialect::MySql,
            &target("sales.売上明細"),
            &PeriodColumn::Date("売上日".into()),
            &months,
            &meta(),
        )
        .unwrap();
        let script = plan.to_sql_script();
        assert!(script.contains(
            "DELETE FROM `sales`.`売上明細` WHERE (`売上日` >= '2026-03-01' AND `売上日` < '2026-04-01') OR (`売上日` >= '2026-11-01' AND `売上日` < '2027-01-01');"
        ));
        assert!(script.contains("DATE_FORMAT(`売上日`, '%Y%m')"));
        assert!(script.contains("START TRANSACTION;"));
        assert!(script.contains("CREATE TEMPORARY TABLE `sales`.`hoppin_stage_"));
        assert!(script.contains("DROP TEMPORARY TABLE IF EXISTS `sales`.`hoppin_stage_"));
        assert!(script.contains("TABLE_SCHEMA = 'sales' AND TABLE_NAME = '売上明細'"));
        assert!(script.contains(r"'C:\\data\\売上明細表_202611.xlsx'"));
        assert!(script.contains("<=>"));
        assert!(script.contains("UNION ALL SELECT '202612'"));
        // The InnoDB check runs before anything is loaded.
        let check = position(
            &plan,
            |s| matches!(s, Step::ExpectZero { reason, .. } if reason.contains("InnoDB")),
        );
        let load = position(&plan, |s| matches!(s, Step::LoadStage { .. }));
        assert!(check < load);
    }

    #[test]
    fn unqualified_mysql_table_uses_current_database() {
        let plan = plan_replace(
            Dialect::MariaDb,
            &target("売上明細"),
            &PeriodColumn::YearMonthText("対象月".into()),
            &Period::Year(2026).into(),
            &meta(),
        )
        .unwrap();
        let script = plan.to_sql_script();
        assert!(script.contains("TABLE_SCHEMA = DATABASE() AND TABLE_NAME = '売上明細'"));
        assert!(script.contains("CREATE TEMPORARY TABLE `hoppin_stage_"));
    }

    #[test]
    fn stage_names_fit_identifier_limits() {
        let long = "とても長い日本語のテーブル名".repeat(3);
        for d in [Dialect::Postgres, Dialect::MySql, Dialect::MariaDb] {
            let s = stage_table_name(d, &long, "hoppin-202611-20261216T073500Z-1a2b3c4d");
            let bare = s.rsplit('.').next().unwrap().trim_matches(['"', '`']);
            assert!(bare.len() <= d.max_ident_len(), "{s}");
            assert_ne!(s, stage_table_name(d, &long, "other-run"));
        }
    }

    #[test]
    fn cleared_months_without_input() {
        let m = LoadMeta {
            cleared: vec![Period::month(2026, 10).unwrap()],
            ..LoadMeta::new("r")
        };
        let plan = plan_replace(
            Dialect::Postgres,
            &target("t"),
            &PeriodColumn::Date("売上日".into()),
            &MonthSet::new([]),
            &m,
        )
        .unwrap();
        assert!(
            !plan
                .steps
                .iter()
                .any(|s| matches!(s, Step::LoadStage { .. } | Step::ExpectZero { .. }))
        );
        let script = plan.to_sql_script();
        assert!(script.contains(r#"WHERE "売上日" >= '2026-10-01' AND "売上日" < '2026-11-01'"#));
        assert!(script.contains("'(none)', NULL, '202610', '', NULL, 'sha256:"));
    }

    #[test]
    fn unchanged_check_needs_hashes() {
        let col = PeriodColumn::YearMonthText("対象月".into());
        let nov: MonthSet = Period::month(2026, 11).unwrap().into();
        let plain = plan_replace(Dialect::MySql, &target("t"), &col, &nov, &meta()).unwrap();
        assert_eq!(plain.unchanged_check, None);
        let m = LoadMeta {
            source_hashes: vec!["sha256:ab".into()],
            ..meta()
        };
        let p = plan_replace(Dialect::Postgres, &target("t"), &col, &nov, &m).unwrap();
        let check = p.unchanged_check.clone().unwrap();
        // PostgreSQL and MySQL need an alias on the derived table.
        assert!(check.contains(") last_load WHERE fingerprint = 'sha256:"));
        assert!(p.to_sql_script().contains("'sha256:ab', 'sha256:"));
        // A different read setting changes the fingerprint.
        let m2 = LoadMeta {
            read_options: "csv cp932".into(),
            ..m.clone()
        };
        let p2 = plan_replace(Dialect::Postgres, &target("t"), &col, &nov, &m2).unwrap();
        assert_ne!(p2.unchanged_check.unwrap(), check);
        assert!(p.history_ddl.contains("source_hashes TEXT"));
    }

    #[test]
    fn append_plan() {
        let plan = plan_append(Dialect::MariaDb, &target("db.売上明細"), &meta()).unwrap();
        let script = plan.to_sql_script();
        assert!(script.starts_with("-- Hoppin append (MariaDB)"));
        assert!(!script.contains("DELETE"));
        assert!(script.contains("INSERT INTO `db`.`売上明細` (`対象月`, `売上日`, `金額`)"));
        assert!(script.contains("'(append)', NULL, NULL"));
        assert!(
            plan.failure_record
                .sql("boom 'x'")
                .ends_with("'(append)', NULL, NULL, 'C:\\\\data\\\\売上明細表_202611.xlsx', NULL, NULL, 0, 'failed', 'boom ''x''')")
        );
    }

    #[test]
    fn append_direct_plan() {
        let mut t = target("db.売上明細");
        assert_eq!(
            plan_append_direct(Dialect::MySql, &t, &meta(), false),
            Err(PlanError::SumColumnNeedsStage("金額".into()))
        );
        t.sum_columns.clear();
        let plan = plan_append_direct(Dialect::MySql, &t, &meta(), true).unwrap();
        let script = plan.to_sql_script();
        assert!(!script.contains("TEMPORARY"), "{script}");
        let begin = position(&plan, |s| matches!(s, Step::Begin(_)));
        let delete = position(
            &plan,
            |s| matches!(s, Step::Sql(q) if q.starts_with("DELETE")),
        );
        let load = position(
            &plan,
            |s| matches!(s, Step::LoadStage { stage, .. } if stage == "`db`.`売上明細`"),
        );
        let rows = position(&plan, |s| matches!(s, Step::SqlWithRows(_)));
        let commit = position(&plan, |s| matches!(s, Step::Commit));
        assert!(begin < delete && delete < load && load < rows && rows < commit);
        assert!(script.contains("'(append)', NULL, NULL, 'C:"));
        assert!(script.contains("NULL, <rows>;"), "{script}");
        // The engine check still runs before anything is written.
        assert!(position(&plan, |s| matches!(s, Step::ExpectZero { .. })) < begin);
        let plain = plan_append_direct(Dialect::Postgres, &t, &meta(), false).unwrap();
        assert!(!plain.to_sql_script().contains("DELETE"));
    }

    #[test]
    fn errors() {
        let col = PeriodColumn::YearMonthText("対象月".into());
        let y = Period::Year(2026).into();
        assert_eq!(
            plan_replace(
                Dialect::Postgres,
                &target("t"),
                &col,
                &MonthSet::new([]),
                &meta()
            ),
            Err(PlanError::NoMonths)
        );
        let mut t = target("t");
        t.sum_columns = vec!["数量".into()];
        assert_eq!(
            plan_replace(Dialect::Postgres, &t, &col, &y, &meta()),
            Err(PlanError::SumColumnNotLoaded("数量".into()))
        );
        let mut t = target("t");
        t.columns = vec!["金額".into()];
        assert_eq!(
            plan_replace(Dialect::MySql, &t, &col, &y, &meta()),
            Err(PlanError::PeriodColumnNotLoaded("対象月".into()))
        );
        let mut t = target("t");
        t.columns.clear();
        assert_eq!(
            plan_append(Dialect::MySql, &t, &meta()),
            Err(PlanError::NoColumns)
        );
        let mut t = target("t");
        t.columns.push("金額".into());
        assert_eq!(
            plan_append(Dialect::Postgres, &t, &meta()),
            Err(PlanError::DuplicateColumn("金額".into()))
        );
        let mut t = target("t");
        t.columns.push("a\0b".into());
        assert!(matches!(
            plan_append(Dialect::MySql, &t, &meta()),
            Err(PlanError::BadName(_))
        ));
    }
}
