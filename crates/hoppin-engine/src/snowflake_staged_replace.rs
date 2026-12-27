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
#[path = "../tests/unit/snowflake_staged_replace_tests.rs"]
mod tests;
