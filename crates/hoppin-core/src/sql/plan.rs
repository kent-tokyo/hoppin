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
