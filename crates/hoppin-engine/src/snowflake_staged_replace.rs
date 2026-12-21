//! Validate a manifest of staged CSV files before replacing exact tuples.
use std::collections::BTreeSet;

use hoppin_snowflake::replace::{quote_ident, quote_name, quote_str};
use hoppin_snowflake::staged_copy::{
    CopyOptions, CopyReport, FileFormat, build_copy_sql, check_csv_header,
};
use hoppin_snowflake::{Executor, SnowflakeConfig};
use serde::Deserialize;

#[derive(Deserialize)]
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

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    name: String,
    rows: u64,
}

impl Manifest {
    pub(crate) fn resolve(
        &mut self,
        expand: impl Fn(&str) -> Result<String, String>,
    ) -> Result<(), String> {
        self.stage = expand(&self.stage)?;
        self.run_id = expand(&self.run_id)?;
        if let Some(work_table) = &mut self.work_table {
            *work_table = expand(work_table)?;
        }
        Ok(())
    }

    pub(crate) async fn execute(&self) -> Result<String, String> {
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
                file.rows == 0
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
        let config = SnowflakeConfig::from_env().map_err(|e| e.to_string())?;
        let mut session = hoppin_snowflake::connect(&config)
            .await
            .map_err(|e| e.to_string())?;
        for file in &self.files {
            check_csv_header(
                &mut session,
                &stage,
                &file.name,
                &self.header_format,
                &self.columns,
            )
            .await
            .map_err(|e| e.to_string())?;
        }
        if temporary {
            session
                .execute(&format!("CREATE TEMPORARY TABLE {work} LIKE {target}"))
                .await
                .map_err(|e| e.to_string())?;
        }
        session
            .execute("BEGIN TRANSACTION")
            .await
            .map_err(|e| e.to_string())?;
        let expected = self
            .files
            .iter()
            .try_fold(0u64, |total, file| total.checked_add(file.rows))
            .and_then(|total| i64::try_from(total).ok());
        let result = async {
            let expected = expected.ok_or("total row count exceeds supported range")?;
            // Validate column availability on both tables before the first COPY.
            session.execute(&format!("SELECT {columns} FROM {target} LIMIT 0")).await.map_err(|e| e.to_string())?;
            session.execute(&format!("SELECT {columns} FROM {work} LIMIT 0")).await.map_err(|e| e.to_string())?;
            if session.query_i64(&format!("SELECT COUNT(*) FROM {work}")).await.map_err(|e| e.to_string())? != 0 {
                return Err("work table must be empty before the run".into());
            }
            let mut diagnostics = Vec::with_capacity(self.files.len());
            for (file, sql) in self.files.iter().zip(&statements) {
                let mut report = CopyReport::default();
                let (_, query_id) = session.copy_query_with_id(sql, &mut report).await
                    .map_err(|e| format!("COPY of {} failed: {e}", file.name))?;
                if !matches!(report.files.as_slice(), [row] if row.loaded() && row.rows_loaded == file.rows && row.rows_parsed == file.rows) {
                    return Err(format!("COPY of {} ({query_id}) must load exactly {} rows: {:?}", file.name, file.rows, report.files));
                }
                diagnostics.push(format!("{}: {} rows ({query_id})", file.name, file.rows));
            }
            if let Some(set) = &self.normalize_set {
                session.execute(&format!("UPDATE {work} SET {set}")).await.map_err(|e| e.to_string())?;
            }
            let actual = session.query_i64(&format!("SELECT COUNT(*) FROM {work} WHERE {scope}")).await.map_err(|e| e.to_string())?;
            let total = session.query_i64(&format!("SELECT COUNT(*) FROM {work}")).await.map_err(|e| e.to_string())?;
            if total != expected || actual != total {
                return Err("work table row count differs from the manifest or contains an out-of-scope row".into());
            }
            let mut counts = Vec::with_capacity(predicates.len());
            for predicate in &predicates {
                let count = session.query_i64(&format!("SELECT COUNT(*) FROM {work} WHERE {predicate}"))
                    .await.map_err(|e| e.to_string())?;
                if count == 0 {
                    return Err(format!("no rows for requested scope {predicate}"));
                }
                counts.push(count);
            }
            session.execute(&format!("DELETE FROM {target} WHERE {scope}")).await.map_err(|e| e.to_string())?;
            session.execute(&format!("INSERT INTO {target} ({columns}) SELECT {columns} FROM {work}"))
                .await.map_err(|e| e.to_string())?;
            for (predicate, count) in predicates.iter().zip(counts) {
                let actual = session.query_i64(&format!("SELECT COUNT(*) FROM {target} WHERE {predicate}")).await.map_err(|e| e.to_string())?;
                if actual != count {
                    return Err(format!("replacement row count mismatch for {predicate}: expected {count}, got {actual}"));
                }
            }
            if !temporary {
                session.execute(&format!("DELETE FROM {work}")).await.map_err(|e| e.to_string())?;
            }
            session.execute("COMMIT").await.map_err(|e| format!("commit outcome may need to be checked in Snowflake: {e}"))?;
            Ok(diagnostics.join(", "))
        }.await;
        if let Err(error) = result {
            return match session.execute("ROLLBACK").await {
                Ok(()) => Err(error),
                Err(rollback) => Err(format!("{error}; rollback failed: {rollback}")),
            };
        }
        result
    }
}
