//! Earlier versions of the definition files: kept in the history file each
//! time the web UI saves one, with who saved it, to compare and to restore.
//! A change made outside the web UI is kept as a version when it is next
//! noticed. Passwords written into a definition are never stored: they are
//! hidden, and a restore takes them from the file as it is now.

use std::path::Path;

use axum::Json;
use axum::extract::{Extension, Query};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};
use sqlx::Row;

use crate::ai::mask::secrets;
use crate::approval;
use crate::auth::Who;
use crate::history::{self, Store};
use crate::pipeline::{self, Pipeline};
use crate::{ApiError, bad_request, base_dir, edits, files, server_error};

/// Versions kept of one file; older ones go.
const KEPT: i64 = 100;
/// Longer definitions are not kept.
const MAX_BYTES: usize = 1024 * 1024;

pub(crate) const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS versions (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    path TEXT NOT NULL,
    at INTEGER NOT NULL,
    by_user TEXT,
    how TEXT NOT NULL,
    hash TEXT NOT NULL,
    text TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS versions_path ON versions (path, id);
";

#[derive(Debug, Clone, Serialize)]
pub struct Version {
    pub id: i64,
    /// Milliseconds since 1970.
    pub at: u64,
    pub by: Option<String>,
    /// `saved`, `created`, `restored`, `tags` or `outside` (found changed).
    pub how: String,
}

/// `text` as it is stored: `None` when it cannot be read, so its
/// passwords cannot be told.
pub(crate) fn hidden(text: &str) -> Option<String> {
    if text.len() > MAX_BYTES {
        return None;
    }
    let p = pipeline::parse_text(text).pipeline?;
    Some(edits::hide_text(text, &secrets(&p)))
}

impl Store {
    /// Keeps `text` as the newest version of `path`, unless it is already.
    pub(crate) async fn keep_version(
        &self,
        path: &str,
        text: &str,
        by: Option<&str>,
        how: &str,
    ) -> Result<(), String> {
        let hash = files::fingerprint(text);
        let what = |e: sqlx::Error| e.to_string();
        let last: Option<String> =
            sqlx::query_scalar("SELECT hash FROM versions WHERE path = ? ORDER BY id DESC LIMIT 1")
                .bind(path)
                .fetch_optional(&self.pool)
                .await
                .map_err(what)?;
        if last.as_deref() == Some(hash.as_str()) {
            return Ok(());
        }
        let Some(stored) = hidden(text) else {
            return Ok(());
        };
        sqlx::query(
            "INSERT INTO versions (path, at, by_user, how, hash, text) VALUES (?, ?, ?, ?, ?, ?)",
        )
        .bind(path)
        .bind(history::now_millis() as i64)
        .bind(by)
        .bind(how)
        .bind(hash)
        .bind(stored)
        .execute(&self.pool)
        .await
        .map_err(what)?;
        sqlx::query(
            "DELETE FROM versions WHERE path = ?1 AND id NOT IN \
             (SELECT id FROM versions WHERE path = ?1 ORDER BY id DESC LIMIT ?2)",
        )
        .bind(path)
        .bind(KEPT)
        .execute(&self.pool)
        .await
        .map_err(what)?;
        Ok(())
    }

    /// The versions of `path`, newest first.
    pub(crate) async fn versions(&self, path: &str) -> Result<Vec<Version>, String> {
        let rows = sqlx::query(
            "SELECT id, at, by_user, how FROM versions WHERE path = ? ORDER BY id DESC",
        )
        .bind(path)
        .fetch_all(&self.pool)
        .await
        .map_err(|e| e.to_string())?;
        Ok(rows
            .iter()
            .map(|r| Version {
                id: r.get("id"),
                at: r.get::<i64, _>("at") as u64,
                by: r.get("by_user"),
                how: r.get("how"),
            })
            .collect())
    }

    /// The path and stored text of version `id`, and the text before it.
    pub(crate) async fn version(
        &self,
        id: i64,
    ) -> Result<Option<(String, String, Option<String>)>, String> {
        let what = |e: sqlx::Error| e.to_string();
        let Some(r) = sqlx::query("SELECT path, text FROM versions WHERE id = ?")
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_err(what)?
        else {
            return Ok(None);
        };
        let path: String = r.get("path");
        let before = sqlx::query_scalar(
            "SELECT text FROM versions WHERE path = ? AND id < ? ORDER BY id DESC LIMIT 1",
        )
        .bind(&path)
        .bind(id)
        .fetch_optional(&self.pool)
        .await
        .map_err(what)?;
        Ok(Some((path, r.get("text"), before)))
    }

    /// The versions of a moved file go with it.
    pub(crate) async fn move_versions(&self, from: &str, to: &str) -> Result<(), String> {
        sqlx::query("UPDATE versions SET path = ? WHERE path = ?")
            .bind(to)
            .bind(from)
            .execute(&self.pool)
            .await
            .map(|_| ())
            .map_err(|e| e.to_string())
    }
}

/// Keeps what a save replaced (when it was not yet kept) and what it wrote.
/// A failure only loses the version, never the save.
pub(crate) async fn saved(
    path: &str,
    before: Option<&str>,
    after: &str,
    by: Option<&str>,
    how: &str,
) {
    let Some(store) = history::store() else {
        return;
    };
    if let Some(before) = before {
        let _ = store.keep_version(path, before, None, "outside").await;
    }
    if let Err(e) = store.keep_version(path, after, by, how).await {
        eprintln!("could not keep a version of {path}: {e}");
    }
}

/// The text of the definition file `rel` in the folder, when it is one.
fn read_file(base: &Path, rel: &str) -> Result<String, String> {
    let path = crate::library::definition_path(base, rel)?;
    if files::is_hop(rel) {
        return Err(format!(
            "{rel}: versions are kept of Hoppin definitions only"
        ));
    }
    std::fs::read_to_string(path).map_err(|e| format!("{rel}: {e}"))
}

/// What differs between two definitions.
#[derive(Debug, Default, PartialEq, Serialize)]
pub struct Changes {
    pub added: Vec<String>,
    pub removed: Vec<String>,
    pub changed: Vec<Changed>,
    /// The links between steps.
    pub links: bool,
    pub parameters: bool,
    /// The functions, or the files they come from.
    pub functions: bool,
    /// Name, description or tags.
    pub about: bool,
}

#[derive(Debug, PartialEq, Serialize)]
pub struct Changed {
    pub step: String,
    /// The settings that differ; `type` for another kind of step.
    pub keys: Vec<String>,
}

fn changes(old: &Pipeline, new: &Pipeline) -> Changes {
    let find = |p: &Pipeline, name: &str| p.steps.iter().find(|s| s.name == name).cloned();
    let mut c = Changes {
        links: old.hops != new.hops,
        parameters: old.parameters != new.parameters,
        functions: old.functions != new.functions || old.function_files != new.function_files,
        about: old.name != new.name || old.description != new.description || old.tags != new.tags,
        ..Changes::default()
    };
    for s in &old.steps {
        if find(new, &s.name).is_none() {
            c.removed.push(s.name.clone());
        }
    }
    for s in &new.steps {
        let Some(was) = find(old, &s.name) else {
            c.added.push(s.name.clone());
            continue;
        };
        let value = |of: &pipeline::Step, k: &str| {
            of.fields
                .iter()
                .find(|f| f.key == k)
                .map(|f| f.value.clone())
        };
        let mut keys: Vec<String> = Vec::new();
        if was.ty != s.ty {
            keys.push("type".into());
        }
        for f in was.fields.iter().chain(&s.fields) {
            if !keys.contains(&f.key) && value(&was, &f.key) != value(s, &f.key) {
                keys.push(f.key.clone());
            }
        }
        if !keys.is_empty() {
            c.changed.push(Changed {
                step: s.name.clone(),
                keys,
            });
        }
    }
    c
}

#[derive(Deserialize)]
pub(crate) struct List {
    path: String,
}

#[derive(Serialize)]
struct Listing {
    /// False when `hoppin serve` keeps no history file.
    kept: bool,
    versions: Vec<Version>,
    /// The version of the file as it is, to restore over it.
    current: String,
}

fn gone(what: String) -> Response {
    (StatusCode::NOT_FOUND, Json(ApiError::new(what))).into_response()
}

/// `GET /api/versions?path=REL`
pub(crate) async fn list(Query(q): Query<List>) -> Response {
    let text = match tokio::task::spawn_blocking({
        let path = q.path.clone();
        move || read_file(&base_dir(), &path)
    })
    .await
    {
        Ok(Ok(t)) => t,
        Ok(Err(e)) => return bad_request(e),
        Err(e) => return server_error(e.to_string()),
    };
    let current = files::fingerprint(&text);
    let Some(store) = history::store() else {
        return Json(Listing {
            kept: false,
            versions: Vec::new(),
            current,
        })
        .into_response();
    };
    // What was changed outside the web UI is kept now.
    let found = async {
        store.keep_version(&q.path, &text, None, "outside").await?;
        store.versions(&q.path).await
    };
    match found.await {
        Ok(versions) => Json(Listing {
            kept: true,
            versions,
            current,
        })
        .into_response(),
        Err(e) => server_error(e),
    }
}

#[derive(Serialize)]
struct Compared {
    /// The version, and the one before it (empty for the first).
    text: String,
    before: String,
    /// The file as it is now, passwords hidden.
    current: String,
    since_before: Changes,
    to_current: Changes,
}

fn parsed(text: &str) -> Pipeline {
    pipeline::parse_text(text).pipeline.unwrap_or_default()
}

/// `GET /api/versions/{id}`
pub(crate) async fn show(axum::extract::Path(id): axum::extract::Path<i64>) -> Response {
    let Some(store) = history::store() else {
        return gone("no history is kept".into());
    };
    let (path, text, before) = match store.version(id).await {
        Ok(Some(v)) => v,
        Ok(None) => return gone(format!("no version {id}")),
        Err(e) => return server_error(e),
    };
    let current = tokio::task::spawn_blocking(move || read_file(&base_dir(), &path)).await;
    let current = match current {
        Ok(Ok(t)) => hidden(&t).unwrap_or_default(),
        Ok(Err(e)) => return bad_request(e),
        Err(e) => return server_error(e.to_string()),
    };
    let before = before.unwrap_or_default();
    let since_before = if before.is_empty() {
        Changes::default()
    } else {
        changes(&parsed(&before), &parsed(&text))
    };
    let to_current = changes(&parsed(&text), &parsed(&current));
    Json(Compared {
        text,
        before,
        current,
        since_before,
        to_current,
    })
    .into_response()
}

#[derive(Deserialize)]
pub(crate) struct Restore {
    /// The version of the file seen when the restore was asked.
    current: String,
}

/// The text to write for the stored `old` over `now`: hidden passwords are
/// taken from `now`.
pub(crate) fn restored_text(old: &str, now: &str) -> Result<String, String> {
    if !old.contains(edits::HIDDEN) {
        return Ok(old.to_string());
    }
    let old = pipeline::parse_text(old)
        .pipeline
        .ok_or("this version cannot be read")?;
    let now = pipeline::parse_text(now)
        .pipeline
        .ok_or("the file as it is cannot be read; its passwords are needed to restore")?;
    let answer = pipeline::compose(&edits::restored(&now, &old)?);
    match answer.problem {
        Some(p) => Err(p.message),
        None => Ok(answer.toml),
    }
}

/// `POST /api/versions/{id}/restore`
pub(crate) async fn restore(
    Extension(who): Extension<Who>,
    axum::extract::Path(id): axum::extract::Path<i64>,
    Json(r): Json<Restore>,
) -> Response {
    let Some(store) = history::store() else {
        return gone("no history is kept".into());
    };
    let (path, old) = match store.version(id).await {
        Ok(Some((path, text, _))) => (path, text),
        Ok(None) => return gone(format!("no version {id}")),
        Err(e) => return server_error(e),
    };
    let rules = match approval::rules(&who).await {
        Ok(r) => r,
        Err(e) => return server_error(e),
    };
    let waits = rules.covers(&path);
    let rel = path.clone();
    let done = tokio::task::spawn_blocking(move || {
        let _changing = files::changing();
        let bad = |e| (StatusCode::BAD_REQUEST, e);
        let now = read_file(&base_dir(), &rel).map_err(bad)?;
        if files::fingerprint(&now) != r.current {
            return Err((
                StatusCode::CONFLICT,
                "the file was changed since it was looked at; open the versions again".to_string(),
            ));
        }
        let text = restored_text(&old, &now).map_err(bad)?;
        let file = crate::library::definition_path(&base_dir(), &rel).map_err(bad)?;
        if !waits {
            files::save_text(&file, &text).map_err(bad)?;
        }
        Ok((now, text))
    })
    .await;
    match done {
        Ok(Ok((before, after))) if waits => {
            let change = approval::Change {
                path,
                before: Some(before),
                after,
                how: "restored",
            };
            approval::proposed(&change, &who).await
        }
        Ok(Ok((before, after))) => {
            let by = who.0.as_ref().map(|u| u.name.as_str());
            saved(&path, Some(&before), &after, by, "restored").await;
            Json(serde_json::json!({ "path": path })).into_response()
        }
        Ok(Err((status, e))) => (status, Json(ApiError::new(e))).into_response(),
        Err(e) => server_error(e.to_string()),
    }
}

#[cfg(test)]
#[path = "../tests/unit/versions_tests.rs"]
mod tests;
