//! Validate a manifest of staged CSV files before replacing exact tuples.
use std::collections::BTreeSet;

use hoppin_snowflake::replace::{quote_ident, quote_name, quote_str};
use hoppin_snowflake::staged_copy::{
    CopyOptions, CopyReport, FileFormat, build_copy_sql, check_csv_header,
};
use hoppin_snowflake::{Executor, SnowflakeConfig};
use serde::Deserialize;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub(crate) struct Manifest {
    target: String,
    stage: String,
    run_id: String,
    work_table: Option<String>,
    header_format: String,
    columns: Vec<String>,
    scope_columns: Vec<String>,
    scopes: Vec<Vec<String>>,
    files: Vec<File>,
    normalize_set: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    name: String,
    rows: ExpectedRows,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum ExpectedRows {
    Fixed(u64),
    Variable(String),
}

impl ExpectedRows {
    fn number(&self) -> Result<u64, String> {
        match self {
            Self::Fixed(value) if *value > 0 => Ok(*value),
            _ => Err("file row counts must resolve to positive integers".into()),
        }
    }
    fn valid_template(&self) -> bool {
        match self {
            Self::Fixed(value) => *value > 0,
            Self::Variable(value) => value
                .strip_prefix("${")
                .and_then(|v| v.strip_suffix('}'))
                .is_some_and(|name| {
                    !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
                }),
        }
    }
}

/// Check the static shape of a manifest without expanding runtime values or
/// connecting to Snowflake. Full validation occurs again at execution.
pub fn validate_template(source: &str) -> Result<(), String> {
    let value: Manifest =
        toml::from_str(source).map_err(|_| "invalid staged replacement manifest TOML")?;
    if value.target.trim().is_empty()
        || value.stage.trim().is_empty()
        || value.run_id.trim().is_empty()
        || value.header_format.trim().is_empty()
        || value.files.is_empty()
        || value.files.iter().any(|file| {
            file.name.trim().is_empty()
                || !file.rows.valid_template()
                || (!file.name.contains("${")
                    && (file.name == "."
                        || file.name == ".."
                        || !file
                            .name
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))))
        })
        || value
            .files
            .iter()
            .map(|file| &file.name)
            .collect::<BTreeSet<_>>()
            .len()
            != value.files.len()
        || value.columns.is_empty()
        || value
            .columns
            .iter()
            .any(|column| column.is_empty() || column.chars().any(char::is_control))
        || value
            .columns
            .iter()
            .map(|column| column.to_uppercase())
            .collect::<BTreeSet<_>>()
            .len()
            != value.columns.len()
        || value.scope_columns.is_empty()
        || value.scope_columns.iter().collect::<BTreeSet<_>>().len() != value.scope_columns.len()
        || value
            .scope_columns
            .iter()
            .any(|column| !value.columns.contains(column))
        || value.scopes.is_empty()
        || value.scopes.iter().collect::<BTreeSet<_>>().len() != value.scopes.len()
        || value
            .scopes
            .iter()
            .any(|scope| scope.len() != value.scope_columns.len())
        || value
            .normalize_set
            .as_ref()
            .is_some_and(|sql| sql.trim().is_empty() || sql.contains(';'))
    {
        return Err("staged replacement manifest has incomplete files, columns or scopes".into());
    }
    if !source.contains("${") {
        value.prepare()?;
    }
    Ok(())
}

impl Manifest {
    pub(crate) fn resolve(
        &mut self,
        expand: impl Fn(&str) -> Result<String, String>,
    ) -> Result<(), String> {
        self.target = expand(&self.target)?;
        self.stage = expand(&self.stage)?;
        self.run_id = expand(&self.run_id)?;
        self.header_format = expand(&self.header_format)?;
        for file in &mut self.files {
            file.name = expand(&file.name)?;
            if let ExpectedRows::Variable(expression) = &file.rows {
                if !file.rows.valid_template() {
                    return Err("file rows variable must be a single ${NAME} reference".into());
                }
                let resolved = expand(expression)?;
                let count = resolved
                    .parse::<u64>()
                    .ok()
                    .filter(|value| *value > 0)
                    .ok_or("file row counts must resolve to positive integers")?;
                file.rows = ExpectedRows::Fixed(count);
            }
        }
        for scope in &mut self.scopes {
            for value in scope {
                *value = expand(value)?;
            }
        }
        if let Some(work_table) = &mut self.work_table {
            *work_table = expand(work_table)?;
        }
        Ok(())
    }

    fn prepare(&self) -> Result<Plan, String> {
        if self.run_id.is_empty()
            || !self
                .run_id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
            || !self.stage.split_once('/').is_some_and(|(_, prefix)| {
                prefix.trim_end_matches('/').rsplit('/').next() == Some(self.run_id.as_str())
            })
        {
            return Err("stage must end with the current run-id path component".into());
        }
        if self.files.is_empty()
            || self.files.iter().any(|file| {
                file.rows.number().is_err()
                    || file.name.is_empty()
                    || file.name == "."
                    || file.name == ".."
                    || !file
                        .name
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
            })
            || self
                .files
                .iter()
                .map(|file| &file.name)
                .collect::<BTreeSet<_>>()
                .len()
                != self.files.len()
        {
            return Err(
                "files must list distinct CSV basenames and positive expected row counts".into(),
            );
        }
        if self.columns.is_empty()
            || self.scope_columns.is_empty()
            || self.scopes.is_empty()
            || self
                .scopes
                .iter()
                .any(|scope| scope.len() != self.scope_columns.len())
            || self.scopes.iter().collect::<BTreeSet<_>>().len() != self.scopes.len()
            || self.scope_columns.iter().collect::<BTreeSet<_>>().len() != self.scope_columns.len()
            || self
                .scope_columns
                .iter()
                .any(|column| !self.columns.contains(column))
            || self
                .columns
                .iter()
                .any(|column| column.is_empty() || column.chars().any(char::is_control))
            || self
                .columns
                .iter()
                .map(|column| column.to_uppercase())
                .collect::<BTreeSet<_>>()
                .len()
                != self.columns.len()
        {
            return Err(
                "list unique target columns and complete, distinct replacement tuples".into(),
            );
        }
        if self
            .normalize_set
            .as_ref()
            .is_some_and(|sql| sql.trim().is_empty() || sql.contains(';'))
        {
            return Err("normalize-set must contain the assignments of one UPDATE".into());
        }
        let stage = format!("{}/", self.stage.trim_end_matches('/'));
        let temporary = self.work_table.is_none();
        let work = self
            .work_table
            .clone()
            .unwrap_or_else(|| format!("HOPPIN_REPLACE_{:016X}", fastrand::u64(..)));
        let valid_table = |name: &str| {
            name.split('.').count() <= 3
                && name.split('.').all(|component| {
                    !component.is_empty() && !component.chars().any(char::is_control)
                })
        };
        if !valid_table(&self.target)
            || !valid_table(&work)
            || self.target.rsplit('.').next() == work.rsplit('.').next()
            || (!temporary && (self.target.split('.').count() != 3 || work.split('.').count() != 3))
        {
            return Err("use distinct valid target and work table names, fully qualified for a precreated work table".into());
        }
        let statements = self
            .files
            .iter()
            .map(|file| {
                build_copy_sql(
                    &work,
                    &stage,
                    std::slice::from_ref(&file.name),
                    FileFormat::Csv,
                    CopyOptions {
                        match_by_name: true,
                        force: true,
                        ..CopyOptions::default()
                    },
                )
            })
            .collect::<Result<Vec<_>, _>>()?;
        let target = quote_name(&self.target);
        let work = quote_name(&work);
        let columns = self
            .columns
            .iter()
            .map(|name| quote_ident(name))
            .collect::<Vec<_>>()
            .join(", ");
        let predicates = self
            .scopes
            .iter()
            .map(|scope| {
                self.scope_columns
                    .iter()
                    .zip(scope)
                    .map(|(column, value)| {
                        format!("{} = {}", quote_ident(column), quote_str(value))
                    })
                    .collect::<Vec<_>>()
                    .join(" AND ")
            })
            .collect::<Vec<_>>();
        let scope = format!(
            "({})",
            predicates
                .iter()
                .map(|p| format!("({p})"))
                .collect::<Vec<_>>()
                .join(" OR ")
        );
        let expected = self
            .files
            .iter()
            .try_fold(0u64, |total, file| {
                total.checked_add(file.rows.number().ok()?)
            })
            .and_then(|total| i64::try_from(total).ok())
            .ok_or("total row count exceeds supported range")?;
        Ok(Plan {
            stage,
            target,
            work,
            temporary,
            columns,
            predicates,
            scope,
            statements,
            expected,
        })
    }

    pub(crate) async fn execute(&self, connection: Option<&str>) -> Result<String, String> {
        let plan = self.prepare()?;
        let config = SnowflakeConfig::from_connection(connection).map_err(|e| e.to_string())?;
        let mut session = hoppin_snowflake::connect(&config)
            .await
            .map_err(|e| e.to_string())?;
        self.run_plan(&plan, &mut session).await
    }

    async fn run_plan(
        &self,
        plan: &Plan,
        session: &mut impl StagedSession,
    ) -> Result<String, String> {
        for file in &self.files {
            session
                .check_header(&plan.stage, &file.name, &self.header_format, &self.columns)
                .await?;
        }
        if plan.temporary {
            session
                .statement(&format!(
                    "CREATE TEMPORARY TABLE {} LIKE {}",
                    plan.work, plan.target
                ))
                .await?;
        }
        session.statement("BEGIN TRANSACTION").await?;
        let result = async {
            let transaction = session
                .count("SELECT CURRENT_TRANSACTION()")
                .await
                .map_err(|error| format!("cannot identify active transaction: {error}"))?;
            let diagnostics = self.load_and_replace(plan, session, transaction).await?;
            check_transaction(session, transaction).await?;
            Ok::<_, String>((diagnostics, transaction))
        }
        .await;
        let (diagnostics, transaction) = match result {
            Ok(result) => result,
            Err(error) => {
                return match session.statement("ROLLBACK").await {
                    Ok(()) => Err(error),
                    Err(rollback) => Err(format!("{error}; rollback failed: {rollback}")),
                };
            }
        };
        // A lost COMMIT response can mean success. A subsequent ROLLBACK cannot
        // prove otherwise, so never describe it as an aborted transaction.
        session.statement("COMMIT").await.map_err(|error| {
            format!("commit outcome unknown for transaction {transaction}; inspect Snowflake before retrying: {error}")
        })?;
        Ok(diagnostics)
    }

    async fn load_and_replace(
        &self,
        plan: &Plan,
        session: &mut impl StagedSession,
        transaction: i64,
    ) -> Result<String, String> {
        session
            .statement(&format!(
                "SELECT {} FROM {} LIMIT 0",
                plan.columns, plan.target
            ))
            .await?;
        session
            .statement(&format!(
                "SELECT {} FROM {} LIMIT 0",
                plan.columns, plan.work
            ))
            .await?;
        if session
            .count(&format!("SELECT COUNT(*) FROM {}", plan.work))
            .await?
            != 0
        {
            return Err("work table must be empty before the run".into());
        }
        let mut diagnostics = Vec::with_capacity(self.files.len());
        for (file, sql) in self.files.iter().zip(&plan.statements) {
            let expected_rows = file.rows.number()?;
            let (report, query_id) = session
                .copy(sql)
                .await
                .map_err(|error| format!("COPY of {} failed: {error}", file.name))?;
            if query_id.trim().is_empty() {
                return Err(format!("COPY of {} did not return a query ID", file.name));
            }
            let expected_suffix = format!("/{}/{}", self.run_id, file.name);
            if !matches!(report.files.as_slice(), [row] if row.loaded()
                && row.rows_loaded == expected_rows && row.rows_parsed == expected_rows
                && (row.file == file.name || row.file.ends_with(&expected_suffix)))
            {
                return Err(format!(
                    "COPY of {} ({query_id}) must load exactly {} rows from that file: {:?}",
                    file.name, expected_rows, report.files
                ));
            }
            diagnostics.push(format!(
                "{}: {} rows ({query_id})",
                file.name, expected_rows
            ));
        }
        if let Some(set) = &self.normalize_set {
            session
                .statement(&format!("UPDATE {} SET {set}", plan.work))
                .await?;
        }
        let actual = session
            .count(&format!(
                "SELECT COUNT(*) FROM {} WHERE {}",
                plan.work, plan.scope
            ))
            .await?;
        let total = session
            .count(&format!("SELECT COUNT(*) FROM {}", plan.work))
            .await?;
        if total != plan.expected || actual != total {
            return Err(
                "work table row count differs from the manifest or contains an out-of-scope row"
                    .into(),
            );
        }
        let mut counts = Vec::with_capacity(plan.predicates.len());
        for predicate in &plan.predicates {
            let count = session
                .count(&format!(
                    "SELECT COUNT(*) FROM {} WHERE {predicate}",
                    plan.work
                ))
                .await?;
            if count == 0 {
                return Err(format!("no rows for requested scope {predicate}"));
            }
            counts.push(count);
        }
        check_transaction(session, transaction).await?;
        session
            .statement(&format!("DELETE FROM {} WHERE {}", plan.target, plan.scope))
            .await?;
        session
            .statement(&format!(
                "INSERT INTO {} ({}) SELECT {} FROM {}",
                plan.target, plan.columns, plan.columns, plan.work
            ))
            .await?;
        for (predicate, count) in plan.predicates.iter().zip(counts) {
            let actual = session
                .count(&format!(
                    "SELECT COUNT(*) FROM {} WHERE {predicate}",
                    plan.target
                ))
                .await?;
            if actual != count {
                return Err(format!(
                    "replacement row count mismatch for {predicate}: expected {count}, got {actual}"
                ));
            }
        }
        if !plan.temporary {
            session
                .statement(&format!("DELETE FROM {}", plan.work))
                .await?;
        }
        Ok(diagnostics.join(", "))
    }
}

async fn check_transaction(session: &mut impl StagedSession, expected: i64) -> Result<(), String> {
    let actual = session
        .count("SELECT CURRENT_TRANSACTION()")
        .await
        .map_err(|error| {
            format!("cannot confirm transaction {expected}; inspect Snowflake: {error}")
        })?;
    if actual != expected {
        return Err(format!(
            "transaction {expected} changed or ended (current {actual}); update outcome may be unknown, inspect Snowflake"
        ));
    }
    Ok(())
}

struct Plan {
    stage: String,
    target: String,
    work: String,
    temporary: bool,
    columns: String,
    predicates: Vec<String>,
    scope: String,
    statements: Vec<String>,
    expected: i64,
}

trait StagedSession {
    async fn check_header(
        &mut self,
        stage: &str,
        file: &str,
        format: &str,
        columns: &[String],
    ) -> Result<(), String>;
    async fn statement(&mut self, sql: &str) -> Result<(), String>;
    async fn count(&mut self, sql: &str) -> Result<i64, String>;
    async fn copy(&mut self, sql: &str) -> Result<(CopyReport, String), String>;
}

impl StagedSession for hoppin_snowflake::SnowflakeSession {
    async fn check_header(
        &mut self,
        stage: &str,
        file: &str,
        format: &str,
        columns: &[String],
    ) -> Result<(), String> {
        check_csv_header(self, stage, file, format, columns)
            .await
            .map_err(|error| error.to_string())
    }
    async fn statement(&mut self, sql: &str) -> Result<(), String> {
        self.execute(sql).await.map_err(|error| error.to_string())
    }
    async fn count(&mut self, sql: &str) -> Result<i64, String> {
        self.query_i64(sql).await.map_err(|error| error.to_string())
    }
    async fn copy(&mut self, sql: &str) -> Result<(CopyReport, String), String> {
        let mut report = CopyReport::default();
        let (_, id) = self
            .copy_query_with_id(sql, &mut report)
            .await
            .map_err(|error| format!("query ID {:?}: {}", error.query_id, error.error))?;
        Ok((report, id))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hoppin_snowflake::staged_copy::FileResult;

    fn manifest() -> Manifest {
        toml::from_str(
            r#"
target = "DB.PUBLIC.TARGET"
stage = "@DB.PUBLIC.STAGE/runs/run123"
run-id = "run123"
work-table = "DB.PUBLIC.WORK"
header-format = "DB.PUBLIC.HEADER"
columns = ["MONTH", "VALUE"]
scope-columns = ["MONTH"]
scopes = [["2026-04"]]
normalize-set = '"VALUE" = TRIM("VALUE")'
[[files]]
name = "first.csv"
rows = 1
[[files]]
name = "second.csv"
rows = 2
"#,
        )
        .unwrap()
    }

    #[derive(Default)]
    struct Fake {
        calls: Vec<String>,
        failure: &'static str,
        target_rows: i64,
        work_rows: i64,
        old_target: Option<i64>,
        copy_count: usize,
        rollback_fails: bool,
        transaction_checks: usize,
        target_values: Vec<String>,
        old_values: Option<Vec<String>>,
        work_values: Vec<String>,
    }

    impl Fake {
        fn new(failure: &'static str) -> Self {
            Self {
                target_rows: 2,
                failure,
                target_values: vec!["old-A".into(), "old-B".into()],
                ..Self::default()
            }
        }
    }

    impl StagedSession for Fake {
        async fn check_header(
            &mut self,
            _: &str,
            file: &str,
            _: &str,
            _: &[String],
        ) -> Result<(), String> {
            self.calls.push(format!("HEADER {file}"));
            if file == "second.csv" && matches!(self.failure, "missing" | "empty" | "bad-header") {
                return Err(format!("{}: {}", file, self.failure));
            }
            Ok(())
        }
        async fn statement(&mut self, sql: &str) -> Result<(), String> {
            self.calls.push(sql.into());
            let operation = if sql == "BEGIN TRANSACTION" {
                "begin"
            } else if sql == "COMMIT" {
                "commit"
            } else if sql == "ROLLBACK" {
                "rollback"
            } else if sql.starts_with("UPDATE ") {
                "update"
            } else if sql.starts_with("DELETE FROM \"DB\".\"PUBLIC\".\"TARGET\"") {
                "delete"
            } else if sql.starts_with("INSERT INTO ") {
                "insert"
            } else if sql.starts_with("DELETE FROM \"DB\".\"PUBLIC\".\"WORK\"") {
                "cleanup"
            } else {
                "other"
            };
            if operation == "rollback" && self.rollback_fails {
                return Err("rollback failed".into());
            }
            if self.failure == operation {
                return Err(format!("{operation} failed"));
            }
            match operation {
                "begin" => {
                    self.old_target = Some(self.target_rows);
                    self.old_values = Some(self.target_values.clone());
                }
                "delete" => {
                    self.target_rows = 0;
                    self.target_values.clear();
                }
                "insert" => {
                    self.target_rows = self.work_rows;
                    self.target_values = self.work_values.clone();
                }
                "rollback" => {
                    self.target_rows = self.old_target.take().unwrap();
                    self.work_rows = 0;
                    self.target_values = self.old_values.take().unwrap();
                    self.work_values.clear();
                }
                "commit" => {
                    self.old_target = None;
                    self.old_values = None;
                }
                "cleanup" => {
                    self.work_rows = 0;
                    self.work_values.clear();
                }
                _ => (),
            }
            Ok(())
        }
        async fn count(&mut self, sql: &str) -> Result<i64, String> {
            self.calls.push(sql.into());
            if sql == "SELECT CURRENT_TRANSACTION()" {
                self.transaction_checks += 1;
                if (self.failure == "transaction-before-delete" && self.transaction_checks == 2)
                    || (self.failure == "transaction-before-commit" && self.transaction_checks == 3)
                {
                    return Ok(456);
                }
                return Ok(123);
            }
            if sql.contains("\"TARGET\"") {
                Ok(if self.failure == "reconcile" {
                    self.target_rows + 1
                } else {
                    self.target_rows
                })
            } else if self.failure == "out-of-scope" && sql.contains(" WHERE ") {
                Ok(0)
            } else {
                Ok(self.work_rows)
            }
        }
        async fn copy(&mut self, sql: &str) -> Result<(CopyReport, String), String> {
            self.copy_count += 1;
            self.calls.push(format!("COPY {} {sql}", self.copy_count));
            assert!(sql.contains("PURGE = FALSE"));
            let (file, expected) = if self.copy_count == 1 {
                ("first.csv", 1)
            } else {
                ("second.csv", 2)
            };
            if (self.copy_count == 1 && self.failure == "first-copy-error")
                || (self.copy_count == 2 && self.failure == "copy-error")
            {
                return Err("copy failed".into());
            }
            let loaded = if self.copy_count == 2 && self.failure == "zero" {
                0
            } else {
                expected
            };
            self.work_rows += loaded as i64;
            self.work_values
                .extend((0..loaded).map(|index| format!("{file}-{index}")));
            let reported = if self.copy_count == 2 && self.failure == "wrong-file" {
                "wrong.csv"
            } else {
                file
            };
            let mut report = CopyReport::default();
            report.files.push(FileResult {
                file: format!("s3://bucket/runs/run123/{reported}"),
                status: if self.copy_count == 2 && self.failure == "partial" {
                    "PARTIALLY_LOADED"
                } else {
                    "LOADED"
                }
                .into(),
                rows_parsed: loaded,
                rows_loaded: loaded,
                errors_seen: u64::from(self.copy_count == 2 && self.failure == "rejected"),
                first_error: (self.copy_count == 2 && self.failure == "first-error")
                    .then(|| "bad row".into()),
            });
            Ok((
                report,
                if self.copy_count == 2 && self.failure == "missing-id" {
                    "".into()
                } else {
                    format!("query{}", self.copy_count)
                },
            ))
        }
    }

    #[tokio::test]
    async fn preflight_fails_before_begin_or_target_change() {
        let manifest = manifest();
        let plan = manifest.prepare().unwrap();
        for fault in ["missing", "empty", "bad-header"] {
            let mut db = Fake::new(fault);
            assert!(manifest.run_plan(&plan, &mut db).await.is_err(), "{fault}");
            assert_eq!(db.target_rows, 2);
            assert_eq!(db.target_values, ["old-A", "old-B"]);
            assert_eq!(db.calls, ["HEADER first.csv", "HEADER second.csv"]);
        }
    }

    #[tokio::test]
    async fn failures_in_any_copy_or_update_leave_old_target() {
        let manifest = manifest();
        let plan = manifest.prepare().unwrap();
        for fault in [
            "first-copy-error",
            "copy-error",
            "zero",
            "wrong-file",
            "missing-id",
            "partial",
            "rejected",
            "first-error",
            "update",
            "out-of-scope",
            "transaction-before-delete",
            "transaction-before-commit",
            "delete",
            "insert",
            "reconcile",
            "cleanup",
        ] {
            let mut db = Fake::new(fault);
            let err = manifest.run_plan(&plan, &mut db).await.unwrap_err();
            assert_eq!(db.target_rows, 2, "{fault}: {err}");
            assert_eq!(db.target_values, ["old-A", "old-B"], "{fault}: {err}");
            assert_eq!(db.work_rows, 0, "{fault}: {err}");
            assert_eq!(db.calls.last().unwrap(), "ROLLBACK", "{fault}: {err}");
            if matches!(
                fault,
                "first-copy-error"
                    | "copy-error"
                    | "zero"
                    | "wrong-file"
                    | "missing-id"
                    | "partial"
                    | "rejected"
                    | "first-error"
                    | "update"
                    | "out-of-scope"
                    | "transaction-before-delete"
            ) {
                assert!(
                    !db.calls
                        .iter()
                        .any(|sql| sql.starts_with("DELETE FROM \"DB\".\"PUBLIC\".\"TARGET\"")),
                    "{fault}"
                );
            }
        }
    }

    #[tokio::test]
    async fn successful_run_commits_once_and_failed_commit_is_unknown() {
        let manifest = manifest();
        let plan = manifest.prepare().unwrap();
        let mut db = Fake::new("");
        let output = manifest.run_plan(&plan, &mut db).await.unwrap();
        assert_eq!(db.target_rows, 3);
        assert_eq!(
            db.target_values,
            ["first.csv-0", "second.csv-0", "second.csv-1"]
        );
        assert_eq!(db.work_rows, 0);
        assert_eq!(db.calls.last().unwrap(), "COMMIT");
        assert!(output.contains("first.csv: 1 rows (query1)"));
        assert!(output.contains("second.csv: 2 rows (query2)"));
        let mut db = Fake::new("commit");
        let error = manifest.run_plan(&plan, &mut db).await.unwrap_err();
        assert!(error.contains("commit outcome unknown"));
        assert_eq!(db.calls.last().unwrap(), "COMMIT");
        assert!(!db.calls.iter().any(|call| call == "ROLLBACK"));
    }

    #[tokio::test]
    async fn rollback_failure_preserves_original_error_and_does_not_claim_success() {
        let manifest = manifest();
        let plan = manifest.prepare().unwrap();
        let mut db = Fake::new("copy-error");
        db.rollback_fails = true;
        let error = manifest.run_plan(&plan, &mut db).await.unwrap_err();
        assert!(
            error.contains("COPY of second.csv failed") && error.contains("rollback failed"),
            "{error}"
        );
        assert!(!db.calls.iter().any(|sql| sql == "COMMIT"));
    }

    #[test]
    fn invalid_manifest_is_rejected_before_connecting() {
        let mut manifest = manifest();
        manifest.files[1].rows = ExpectedRows::Fixed(0);
        assert!(manifest.prepare().is_err());
        manifest.files[1].rows = ExpectedRows::Fixed(2);
        manifest.files[1].name = manifest.files[0].name.clone();
        assert!(manifest.prepare().is_err());
        manifest.files[1].name = "second.csv".into();
        manifest.run_id = "old".into();
        assert!(manifest.prepare().is_err());
    }

    #[test]
    fn resolves_manifest_values_before_validation_and_quotes_scope() {
        let mut manifest = manifest();
        manifest.files[0].name = "sales_${MONTH}.csv".into();
        manifest.scopes[0][0] = "${MONTH}".into();
        manifest
            .resolve(|value| Ok(value.replace("${MONTH}", "202604")))
            .unwrap();
        let plan = manifest.prepare().unwrap();
        assert!(plan.scope.contains("'202604'"));
        assert!(plan.statements[0].contains("sales_202604.csv"));
        manifest.files[0].name = "sales_${MONTH}.csv".into();
        assert!(manifest.resolve(|_| Err("missing MONTH".into())).is_err());
    }

    #[test]
    fn expected_rows_variables_are_resolved_before_any_update() {
        let source = r#"
target = "DB.PUBLIC.TARGET"
stage = "@DB.PUBLIC.STAGE/runs/${RUN_ID}"
run-id = "${RUN_ID}"
header-format = "DB.PUBLIC.HEADER"
columns = ["MONTH", "VALUE"]
scope-columns = ["MONTH"]
scopes = [["${MONTH}"]]
[[files]]
name = "first.csv"
rows = "${ROWS}"
"#;
        validate_template(source).unwrap();
        let expand = |value: &str, count: &str| {
            Ok(value
                .replace("${RUN_ID}", "run123")
                .replace("${MONTH}", "202604")
                .replace("${ROWS}", count))
        };
        let mut good: Manifest = toml::from_str(source).unwrap();
        good.resolve(|s| expand(s, "3")).unwrap();
        assert_eq!(good.prepare().unwrap().expected, 3);
        for count in ["", "0", "-1", "1.5", "18446744073709551616"] {
            let mut bad: Manifest = toml::from_str(source).unwrap();
            assert!(bad.resolve(|s| expand(s, count)).is_err(), "{count:?}");
        }
        for value in ["${}", "${ROWS}x", "${ROWS-N}", "5"] {
            assert!(
                validate_template(&source.replace("${ROWS}", value)).is_err(),
                "{value:?}"
            );
        }
    }
}
