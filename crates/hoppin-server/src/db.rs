//! Database connections for the pipeline editor: try a connection URL and
//! list its tables.
//!
//! The URL may use `${NAME}` like a pipeline file. Values come from the
//! secrets the browser holds (passwords typed in the editor, never saved),
//! then environment variables, then the pipeline's parameters.

use std::time::Duration;

use hoppin_core::sql::Dialect;
use hoppin_db::{Db, redact_url};
use hoppin_engine::definition::substitute;
use serde::{Deserialize, Serialize};

/// Tables listed at most.
pub const MAX_TABLES: usize = 500;

/// How long a connection may take.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// Body of `POST /api/db/test`.
#[derive(Debug, Default, Deserialize)]
pub struct DbRequest {
    pub url: String,
    /// The pipeline's parameters (defaults).
    #[serde(default)]
    pub parameters: Vec<(String, String)>,
    /// Values typed in the editor and kept only in the page (passwords).
    #[serde(default)]
    pub secrets: Vec<(String, String)>,
}

/// Answer of `POST /api/db/test`.
#[derive(Debug, Default, Serialize)]
pub struct DbAnswer {
    pub ok: bool,
    /// `PostgreSQL`, `MySQL`, `MariaDB`, `SQLite`.
    pub dialect: Option<String>,
    pub version: Option<String>,
    /// Tables and views (`schema.table` outside `public` on PostgreSQL).
    pub tables: Vec<String>,
    /// More tables than listed.
    pub more: bool,
    /// Names in the URL with no value.
    pub missing: Vec<String>,
    /// Why it failed (passwords left out).
    pub error: Option<String>,
    /// The URL tried, password masked.
    pub url: String,
}

/// The URL with every `${NAME}` replaced.
pub fn resolve(req: &DbRequest) -> Result<String, Vec<String>> {
    fn get(req: &DbRequest, name: &str, depth: usize) -> Option<String> {
        if let Some((_, v)) = req.secrets.iter().find(|(k, _)| k == name) {
            return Some(v.clone());
        }
        if let Ok(v) = std::env::var(name) {
            return Some(v);
        }
        let default = req
            .parameters
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.clone())?;
        if depth >= 8 {
            return Some(default);
        }
        substitute(&default, &|n| get(req, n, depth + 1)).ok()
    }
    substitute(&req.url, &|n| get(req, n, 0))
}

fn tables_sql(d: Dialect) -> &'static str {
    match d {
        Dialect::Postgres => {
            "SELECT CASE WHEN table_schema = 'public' THEN table_name \
             ELSE table_schema || '.' || table_name END AS name \
             FROM information_schema.tables \
             WHERE table_schema NOT IN ('pg_catalog', 'information_schema') \
             ORDER BY 1"
        }
        Dialect::MySql | Dialect::MariaDb => {
            "SELECT table_name FROM information_schema.tables \
             WHERE table_schema = DATABASE() ORDER BY 1"
        }
        _ => {
            "SELECT name FROM sqlite_master WHERE type IN ('table', 'view') \
             AND name NOT LIKE 'sqlite_%' ORDER BY 1"
        }
    }
}

/// Connects and lists the tables.
pub async fn test(req: DbRequest) -> DbAnswer {
    let url = match resolve(&req) {
        Ok(u) => u,
        Err(missing) => {
            return DbAnswer {
                url: req.url.clone(),
                missing,
                ..DbAnswer::default()
            };
        }
    };
    let mut answer = DbAnswer {
        url: redact_url(&url),
        ..DbAnswer::default()
    };
    if url.starts_with("snowflake://") {
        return test_snowflake(&url, answer).await;
    }
    let hide = |e: String| match url.split_once("://").and_then(|(_, r)| r.rsplit_once('@')) {
        // A driver message may echo the URL.
        Some((auth, _)) => match auth.split_once(':') {
            Some((_, pw)) if !pw.is_empty() => e.replace(pw, "***"),
            _ => e,
        },
        None => e,
    };
    let mut db = match tokio::time::timeout(CONNECT_TIMEOUT, Db::connect(&url)).await {
        Ok(Ok(db)) => db,
        Ok(Err(e)) => {
            answer.error = Some(hide(e.0));
            return answer;
        }
        Err(_) => {
            answer.error = Some(format!(
                "no answer within {} seconds",
                CONNECT_TIMEOUT.as_secs()
            ));
            return answer;
        }
    };
    answer.dialect = Some(db.dialect().to_string());
    answer.version = Some(db.version().to_string()).filter(|v| !v.is_empty());
    match db.query_text(tables_sql(db.dialect())).await {
        Ok(rows) => {
            answer.more = rows.len() > MAX_TABLES;
            answer.tables = rows
                .into_iter()
                .take(MAX_TABLES)
                .filter_map(|r| r.into_iter().next().flatten())
                .collect();
            answer.ok = true;
        }
        Err(e) => answer.error = Some(hide(e.0)),
    }
    answer
}

/// How long a Snowflake connection and its two queries may take: a suspended
/// warehouse has to start first.
const SNOWFLAKE_TIMEOUT: Duration = Duration::from_secs(60);

/// The same test for `snowflake://`, whose account and credentials come from
/// environment variables.
async fn test_snowflake(url: &str, mut answer: DbAnswer) -> DbAnswer {
    let url = url.to_string();
    let found = tokio::task::spawn_blocking(move || {
        hoppin_engine::snowflake_probe::probe_blocking(&url, MAX_TABLES, SNOWFLAKE_TIMEOUT)
    })
    .await
    .unwrap_or_else(|e| Err(e.to_string()));
    match found {
        Ok(found) => {
            answer.ok = true;
            answer.dialect = Some("Snowflake".into());
            answer.version = found.version;
            answer.tables = found.tables;
            answer.more = found.more;
        }
        Err(e) => answer.error = Some(e),
    }
    answer
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_come_from_secrets_then_parameters() {
        let req = DbRequest {
            url: "${DWH_URL}".into(),
            parameters: vec![
                (
                    "DWH_URL".into(),
                    "postgres://etl:${DWH_PASSWORD}@${DWH_HOST:-localhost}/dwh".into(),
                ),
                ("DWH_HOST".into(), "db.internal".into()),
            ],
            secrets: vec![("DWH_PASSWORD".into(), "pa:ss".into())],
        };
        assert_eq!(
            resolve(&req).unwrap(),
            "postgres://etl:pa:ss@db.internal/dwh"
        );
        let req = DbRequest {
            url: "postgres://etl:${NO_SUCH_PASSWORD_X}@h/d".into(),
            ..DbRequest::default()
        };
        assert_eq!(resolve(&req).unwrap_err(), ["NO_SUCH_PASSWORD_X"]);
    }

    #[tokio::test]
    async fn snowflake_uses_the_named_connection() {
        let a = test(DbRequest {
            url: "snowflake://hoppintestunset".into(),
            ..DbRequest::default()
        })
        .await;
        assert!(!a.ok);
        assert!(
            a.error
                .as_deref()
                .is_some_and(|e| e.contains("HOPPIN_SNOWFLAKE_HOPPINTESTUNSET_")),
            "{:?}",
            a.error
        );
    }

    #[tokio::test]
    async fn sqlite_lists_tables() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.db");
        let url = format!("sqlite:{}?mode=rwc", path.display());
        let mut db = Db::connect(&url).await.unwrap();
        db.execute("CREATE TABLE 売上 (id INTEGER); CREATE VIEW v AS SELECT 1")
            .await
            .unwrap();
        drop(db);
        let a = test(DbRequest {
            url,
            ..DbRequest::default()
        })
        .await;
        assert!(a.ok, "{:?}", a.error);
        assert_eq!(a.dialect.as_deref(), Some("SQLite"));
        assert_eq!(a.tables, ["v", "売上"]);

        let a = test(DbRequest {
            url: "db2://x".into(),
            ..DbRequest::default()
        })
        .await;
        assert!(!a.ok);
        assert!(a.error.unwrap().contains("unsupported"));
    }
}
