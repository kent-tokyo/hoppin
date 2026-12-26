//! Who did what: every request that changes something or starts something is
//! written to the history file with its time, user, target and outcome.
//! Requests that only read or check are not. A request is logged by its
//! path, so a route added later is logged without a change here. No request
//! body is kept, only the name or file it was about.

use axum::Json;
use axum::body::{Body, to_bytes};
use axum::extract::{Query, Request};
use axum::http::{Method, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};
use sqlx::Row;

use crate::auth::Who;
use crate::history::{self, Store, mask_urls};
use crate::{ApiError, server_error};

/// Entries are kept this long.
const KEPT_DAYS: u64 = 400;
/// Larger bodies are not looked into for a target.
const PEEK: u64 = 1024 * 1024;

pub(crate) const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS audit (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    at INTEGER NOT NULL,
    by_user TEXT,
    method TEXT NOT NULL,
    route TEXT NOT NULL,
    target TEXT NOT NULL,
    status INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS audit_at ON audit (at);
";

#[derive(Debug, Clone, Serialize)]
pub struct Entry {
    pub id: i64,
    /// Milliseconds since 1970.
    pub at: u64,
    pub by: Option<String>,
    pub method: String,
    pub route: String,
    /// The file or name it was about.
    pub target: String,
    /// The HTTP status of the answer.
    pub status: u16,
}

/// Requests that only read, check or preview.
fn only_looks(method: &Method, path: &str) -> bool {
    if matches!(*method, Method::GET | Method::HEAD | Method::OPTIONS) {
        return true;
    }
    matches!(
        path,
        "/api/inspect"
            | "/api/excel"
            | "/api/compare-csv"
            | "/api/pipeline/parse"
            | "/api/pipeline/compose"
            | "/api/pipeline/design"
            | "/api/pipeline/column-lineage"
            | "/api/pipeline/import-hop"
            | "/api/pipeline/preview"
            | "/api/pipeline/preview-cached"
            | "/api/pipeline/cache"
            | "/api/schedules/preview"
            | "/api/map/column"
            | "/api/promote/export"
            | "/api/promote/check"
            | "/api/replace/files"
            | "/api/replace/plan"
            | "/api/db/test"
            | "/api/ai/chat"
            | "/api/allowed/preview"
    ) || path.starts_with("/api/pipeline/debug")
        || (path.starts_with("/api/recovery/") && !path.ends_with("/execute"))
}

/// The file or name a JSON body is about.
fn target_of(body: &[u8]) -> String {
    let Ok(v) = serde_json::from_slice::<serde_json::Value>(body) else {
        return String::new();
    };
    ["path", "name"]
        .iter()
        .find_map(|k| v.get(k)?.as_str())
        .or_else(|| v.get("pipeline")?.get("name")?.as_str())
        .map(|s| mask_urls(s).chars().take(200).collect())
        .unwrap_or_default()
}

pub(crate) async fn record(request: Request, next: Next) -> Response {
    let method = request.method().clone();
    let route = request.uri().path().to_string();
    let Some(store) =
        history::store().filter(|_| route.starts_with("/api/") && !only_looks(&method, &route))
    else {
        return next.run(request).await;
    };
    let by = request
        .extensions()
        .get::<Who>()
        .and_then(|w| w.0.as_ref())
        .map(|u| u.name.clone());
    let headers = request.headers();
    let json = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.starts_with("application/json"));
    let small = headers
        .get(header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse::<u64>().ok())
        .is_some_and(|n| n <= PEEK);
    let (request, mut target) = if json && small {
        let (parts, body) = request.into_parts();
        let bytes = match to_bytes(body, PEEK as usize).await {
            Ok(b) => b,
            Err(e) => return server_error(e.to_string()),
        };
        let target = target_of(&bytes);
        (Request::from_parts(parts, Body::from(bytes)), target)
    } else {
        (request, String::new())
    };
    let answer = next.run(request).await;
    // The name signing in is the one in the body.
    let by = by.or_else(|| (route == "/api/sign-in").then(|| std::mem::take(&mut target)));
    if let Err(e) = store
        .note(
            by.as_deref(),
            method.as_str(),
            &route,
            &target,
            answer.status().as_u16(),
        )
        .await
    {
        eprintln!("audit log: {e}");
    }
    answer
}

impl Store {
    pub(crate) async fn note(
        &self,
        by: Option<&str>,
        method: &str,
        route: &str,
        target: &str,
        status: u16,
    ) -> Result<(), String> {
        let now = history::now_millis();
        let what = |e: sqlx::Error| e.to_string();
        sqlx::query(
            "INSERT INTO audit (at, by_user, method, route, target, status) VALUES (?, ?, ?, ?, ?, ?)",
        )
        .bind(now as i64)
        .bind(by)
        .bind(method)
        .bind(route)
        .bind(target)
        .bind(i64::from(status))
        .execute(&self.pool)
        .await
        .map_err(what)?;
        sqlx::query("DELETE FROM audit WHERE at < ?")
            .bind(now.saturating_sub(KEPT_DAYS * 86_400_000) as i64)
            .execute(&self.pool)
            .await
            .map_err(what)?;
        Ok(())
    }

    /// Entries newest first, holding `q` in the user, route or target.
    pub(crate) async fn audit(&self, q: &str, limit: i64) -> Result<Vec<Entry>, String> {
        let like = format!(
            "%{}%",
            q.replace('\\', "\\\\")
                .replace('%', "\\%")
                .replace('_', "\\_")
        );
        let rows = sqlx::query(
            "SELECT * FROM audit WHERE ifnull(by_user, '') LIKE ?1 ESCAPE '\\' \
             OR route LIKE ?1 ESCAPE '\\' OR target LIKE ?1 ESCAPE '\\' \
             ORDER BY id DESC LIMIT ?2",
        )
        .bind(like)
        .bind(limit)
        .fetch_all(&self.pool)
        .await
        .map_err(|e| e.to_string())?;
        Ok(rows
            .iter()
            .map(|r| Entry {
                id: r.get("id"),
                at: r.get::<i64, _>("at") as u64,
                by: r.get("by_user"),
                method: r.get("method"),
                route: r.get("route"),
                target: r.get("target"),
                status: r.get::<i64, _>("status") as u16,
            })
            .collect())
    }
}

/// The entries as CSV for a spreadsheet (see [`crate::run::runs_csv`]).
fn csv(entries: &[Entry]) -> String {
    use chrono::{Local, TimeZone};
    let text = |s: &str| -> String {
        let s = if s.starts_with(['=', '+', '-', '@', '\t', '\r']) {
            format!("'{s}")
        } else {
            s.to_string()
        };
        format!("\"{}\"", s.replace('"', "\"\""))
    };
    let mut out = String::from("\u{feff}time,user,method,route,target,status\r\n");
    for e in entries {
        let time = Local
            .timestamp_millis_opt(e.at as i64)
            .single()
            .map(|t| t.format("%Y-%m-%d %H:%M:%S").to_string())
            .unwrap_or_default();
        out.push_str(&format!(
            "{time},{},{},{},{},{}\r\n",
            text(e.by.as_deref().unwrap_or_default()),
            e.method,
            text(&e.route),
            text(&e.target),
            e.status
        ));
    }
    out
}

#[derive(Deserialize)]
pub(crate) struct Ask {
    #[serde(default)]
    q: String,
    /// `csv` to download all that match.
    #[serde(default)]
    format: String,
}

#[derive(Serialize)]
struct Listing {
    /// False when `hoppin serve` keeps no history file.
    kept: bool,
    entries: Vec<Entry>,
}

/// `GET /api/audit?q=WORD[&format=csv]`
pub(crate) async fn list(Query(a): Query<Ask>) -> Response {
    let Some(store) = history::store() else {
        return Json(Listing {
            kept: false,
            entries: Vec::new(),
        })
        .into_response();
    };
    let all = a.format == "csv";
    match store.audit(&a.q, if all { 1_000_000 } else { 500 }).await {
        Ok(entries) if all => (
            [
                (header::CONTENT_TYPE, "text/csv; charset=utf-8"),
                (
                    header::CONTENT_DISPOSITION,
                    "attachment; filename=\"hoppin-audit.csv\"",
                ),
            ],
            csv(&entries),
        )
            .into_response(),
        Ok(entries) => Json(Listing {
            kept: true,
            entries,
        })
        .into_response(),
        Err(e) => (
            axum::http::StatusCode::INTERNAL_SERVER_ERROR,
            Json(ApiError::new(e)),
        )
            .into_response(),
    }
}

#[cfg(test)]
#[path = "../tests/unit/audit_tests.rs"]
mod tests;
