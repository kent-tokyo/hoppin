//! Changes that wait for another person: in the folders an administrator
//! names, the Web UI does not write a definition but keeps the change as a
//! proposal, which an administrator other than its author approves or
//! rejects. Without users there is no other person, and nothing waits.
//!
//! This holds what is changed through the Web UI only: whoever has a shell
//! on the machine writes the files directly.

use std::path::Path;

use axum::Json;
use axum::extract::{Extension, Path as Id};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};
use sqlx::Row;

use crate::auth::Who;
use crate::history::{self, Store, now_millis};
use crate::{ApiError, bad_request, base_dir, edits, files, library, server_error, versions};

pub(crate) const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS approval_folders (folder TEXT PRIMARY KEY);
CREATE TABLE IF NOT EXISTS proposals (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    path TEXT NOT NULL,
    at INTEGER NOT NULL,
    by_user TEXT NOT NULL,
    how TEXT NOT NULL,
    base TEXT NOT NULL,
    text TEXT NOT NULL,
    status TEXT NOT NULL DEFAULT 'open',
    decided_at INTEGER,
    decided_by TEXT
);
CREATE TABLE IF NOT EXISTS proposal_batches (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    unchanged TEXT NOT NULL
);
";

/// Most folders an administrator names.
const MAX_FOLDERS: usize = 100;
/// Decided proposals listed.
const SHOWN: i64 = 50;

/// The folders whose changes wait; `*` is every file.
#[derive(Debug, Clone, Default)]
pub(crate) struct Rules(Vec<String>);

impl Rules {
    #[cfg(test)]
    pub(crate) fn of(folder: &str) -> Rules {
        Rules(vec![folder.to_string()])
    }

    /// Whether a change to `path` waits. The case of letters is not told
    /// apart, as some file systems do not.
    pub(crate) fn covers(&self, path: &str) -> bool {
        let path = path.to_lowercase();
        self.0.iter().any(|f| {
            f == "*"
                || path
                    .strip_prefix(&f.to_lowercase())
                    .is_some_and(|rest| rest.starts_with('/'))
        })
    }
}

/// The rules for what `who` changes. A list that cannot be read stops the
/// change rather than letting it through.
pub(crate) async fn rules(who: &Who) -> Result<Rules, String> {
    match (&who.0, history::store()) {
        (Some(_), Some(store)) => store.approval_folders().await.map(Rules),
        _ => Ok(Rules::default()),
    }
}

/// A change that was not written.
#[derive(Debug)]
pub(crate) struct Change {
    pub path: String,
    /// The file as it is; none for a new one.
    pub before: Option<String>,
    pub after: String,
    /// Words of the versions: `saved`, `created`, `tags` and so on.
    pub how: &'static str,
}

/// What is kept of `change`: the text with passwords hidden, and the version
/// of the file it was made to.
fn kept(change: &Change) -> Result<(String, String), String> {
    let text = versions::hidden(&change.after)
        .ok_or_else(|| format!("{}: this definition cannot be kept", change.path))?;
    // What is hidden must be in the file now, or approving could not write it.
    if text.contains(edits::HIDDEN) {
        let now = change.before.as_deref().unwrap_or_default();
        let back = versions::restored_text(&text, now);
        if !back.is_ok_and(|t| t == change.after) {
            return Err(format!(
                "{}: a password written into a definition that needs approval cannot be kept; \
                 use a parameter such as ${{NAME_PASSWORD}}",
                change.path
            ));
        }
    }
    let base = change
        .before
        .as_deref()
        .map(files::fingerprint)
        .unwrap_or_default();
    Ok((text, base))
}

async fn insert(
    to: &mut sqlx::SqliteConnection,
    change: &Change,
    (text, base): (String, String),
    user: &str,
    batch: Option<i64>,
) -> Result<i64, String> {
    sqlx::query(
        "INSERT INTO proposals (path, at, by_user, how, base, text, batch) \
         VALUES (?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(&change.path)
    .bind(now_millis() as i64)
    .bind(user)
    .bind(change.how)
    .bind(base)
    .bind(text)
    .bind(batch)
    .execute(to)
    .await
    .map(|r| r.last_insert_rowid())
    .map_err(|e| e.to_string())
}

/// Keeps `change` to be approved; its id.
pub(crate) async fn propose(change: &Change, who: &Who) -> Result<i64, String> {
    let store = history::store().ok_or("no history file keeps what waits for approval")?;
    let user = who.0.as_ref().ok_or("sign in to propose a change")?;
    let keep = kept(change)?;
    let mut db = store.pool.acquire().await.map_err(|e| e.to_string())?;
    insert(&mut db, change, keep, &user.name, None).await
}

/// Keeps `changes` to be approved together: all of them or none are kept,
/// and later written. `unchanged` (path and version) are files they were
/// looked at with, which must still be the same when they are written.
pub(crate) async fn propose_batch(
    changes: &[Change],
    unchanged: &[(String, String)],
    who: &Who,
) -> Result<(), String> {
    let store = history::store().ok_or("no history file keeps what waits for approval")?;
    let user = who.0.as_ref().ok_or("sign in to propose a change")?;
    keep_batch(store, changes, unchanged, &user.name).await
}

async fn keep_batch(
    store: &Store,
    changes: &[Change],
    unchanged: &[(String, String)],
    user: &str,
) -> Result<(), String> {
    let err = |e: sqlx::Error| e.to_string();
    let keeps = changes.iter().map(kept).collect::<Result<Vec<_>, _>>()?;
    let unchanged = serde_json::to_string(unchanged).map_err(|e| e.to_string())?;
    let mut tx = store.pool.begin().await.map_err(err)?;
    let batch = sqlx::query("INSERT INTO proposal_batches (unchanged) VALUES (?)")
        .bind(unchanged)
        .execute(&mut *tx)
        .await
        .map_err(err)?
        .last_insert_rowid();
    for (change, keep) in changes.iter().zip(keeps) {
        insert(&mut tx, change, keep, user, Some(batch)).await?;
    }
    tx.commit().await.map_err(err)
}

/// The answer to a change that now waits.
pub(crate) async fn proposed(change: &Change, who: &Who) -> Response {
    match propose(change, who).await {
        Ok(id) => (
            StatusCode::ACCEPTED,
            Json(serde_json::json!({ "proposed": id })),
        )
            .into_response(),
        Err(e) => bad_request(e),
    }
}

impl Store {
    pub(crate) async fn approval_folders(&self) -> Result<Vec<String>, String> {
        sqlx::query_scalar("SELECT folder FROM approval_folders ORDER BY folder")
            .fetch_all(&self.pool)
            .await
            .map_err(|e| e.to_string())
    }

    async fn set_approval_folders(&self, folders: &[String]) -> Result<(), String> {
        let err = |e: sqlx::Error| e.to_string();
        let mut tx = self.pool.begin().await.map_err(err)?;
        sqlx::query("DELETE FROM approval_folders")
            .execute(&mut *tx)
            .await
            .map_err(err)?;
        for f in folders {
            sqlx::query("INSERT OR IGNORE INTO approval_folders (folder) VALUES (?)")
                .bind(f)
                .execute(&mut *tx)
                .await
                .map_err(err)?;
        }
        tx.commit().await.map_err(err)
    }
}

#[derive(Debug, Serialize)]
struct Proposal {
    id: i64,
    path: String,
    at: u64,
    by: String,
    how: String,
    status: String,
    decided_by: Option<String>,
    /// Changes with the same number are approved or rejected together.
    batch: Option<i64>,
}

fn proposal(r: &sqlx::sqlite::SqliteRow) -> Proposal {
    Proposal {
        id: r.get("id"),
        path: r.get("path"),
        at: r.get::<i64, _>("at") as u64,
        by: r.get("by_user"),
        how: r.get("how"),
        status: match r.get::<String, _>("status") {
            s if s == "applying" => "open".into(),
            s => s,
        },
        decided_by: r.get("decided_by"),
        batch: r.get("batch"),
    }
}

fn need_store() -> Result<&'static Store, Response> {
    history::store().ok_or_else(|| {
        bad_request("approvals are kept in the run history file; start without --no-history")
    })
}

#[derive(Serialize)]
struct Listing {
    /// False without users: nothing waits then.
    on: bool,
    folders: Vec<String>,
    proposals: Vec<Proposal>,
}

/// `GET /api/approvals`
pub(crate) async fn list(Extension(who): Extension<Who>) -> Response {
    let store = match need_store() {
        Ok(s) => s,
        Err(r) => return r,
    };
    let read = async {
        let rows = sqlx::query(
            "SELECT * FROM proposals WHERE status = 'open' OR id IN \
             (SELECT id FROM proposals WHERE status != 'open' ORDER BY id DESC LIMIT ?) \
             ORDER BY status != 'open', id DESC",
        )
        .bind(SHOWN)
        .fetch_all(&store.pool)
        .await
        .map_err(|e| e.to_string())?;
        Ok::<_, String>(Listing {
            on: who.0.is_some(),
            folders: store.approval_folders().await?,
            proposals: rows.iter().map(proposal).collect(),
        })
    };
    match read.await {
        Ok(l) => Json(l).into_response(),
        Err(e) => server_error(e),
    }
}

#[derive(Deserialize)]
pub(crate) struct Folders {
    folders: Vec<String>,
}

/// The names as kept: `a/b`, or `*` for everything.
fn folder_names(given: &[String]) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    for f in given {
        let f = f.trim();
        if f.is_empty() {
            continue;
        }
        let name = if f == "*" {
            f.to_string()
        } else {
            library::folder_name(f)?
        };
        if !name.is_empty() && !out.contains(&name) {
            out.push(name);
        }
    }
    if out.len() > MAX_FOLDERS {
        return Err(format!("name up to {MAX_FOLDERS} folders"));
    }
    Ok(out)
}

/// `POST /api/approvals/folders`
pub(crate) async fn set_folders(
    Extension(who): Extension<Who>,
    Json(r): Json<Folders>,
) -> Response {
    let store = match need_store() {
        Ok(s) => s,
        Err(r) => return r,
    };
    if who.0.is_none() {
        return bad_request("approval needs users: see `hoppin users --help`");
    }
    let folders = match folder_names(&r.folders) {
        Ok(f) => f,
        Err(e) => return bad_request(e),
    };
    match store.set_approval_folders(&folders).await {
        Ok(()) => Json(serde_json::json!({ "folders": folders })).into_response(),
        Err(e) => server_error(e),
    }
}

/// The file at `path` now; none when it is not there.
fn current(base: &Path, path: &str) -> Result<Option<String>, String> {
    if std::fs::symlink_metadata(base.join(path)).is_err() {
        return Ok(None);
    }
    let file = library::definition_path(base, path)?;
    std::fs::read_to_string(file)
        .map(Some)
        .map_err(|e| format!("{path}: {e}"))
}

async fn found(store: &Store, id: i64) -> Result<(Proposal, String, String), Response> {
    let row = sqlx::query("SELECT * FROM proposals WHERE id = ?")
        .bind(id)
        .fetch_optional(&store.pool)
        .await
        .map_err(|e| server_error(e.to_string()))?
        .ok_or_else(|| {
            (
                StatusCode::NOT_FOUND,
                Json(ApiError::new(format!("no proposal {id}"))),
            )
                .into_response()
        })?;
    Ok((proposal(&row), row.get("base"), row.get("text")))
}

#[derive(Serialize)]
struct Shown {
    #[serde(flatten)]
    proposal: Proposal,
    text: String,
    /// The file as it is now, passwords hidden.
    current: String,
    /// The file is no longer what the change was made to.
    stale: bool,
}

/// `GET /api/approvals/{id}`
pub(crate) async fn show(Id(id): Id<i64>) -> Response {
    let store = match need_store() {
        Ok(s) => s,
        Err(r) => return r,
    };
    let (proposal, base, text) = match found(store, id).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let path = proposal.path.clone();
    match tokio::task::spawn_blocking(move || current(&base_dir(), &path)).await {
        Ok(Ok(now)) => {
            let stale = now.as_deref().map(files::fingerprint).unwrap_or_default() != base;
            let current = now
                .as_deref()
                .and_then(versions::hidden)
                .unwrap_or_default();
            Json(Shown {
                proposal,
                text,
                current,
                stale,
            })
            .into_response()
        }
        Ok(Err(e)) => bad_request(e),
        Err(e) => server_error(e.to_string()),
    }
}

type Refusal = (StatusCode, String);

/// An approved change checked against the file there now.
struct Checked {
    path: String,
    before: Option<String>,
    after: String,
    /// Written already, by an approval that stopped before it was recorded.
    there: bool,
}

/// Checks that `text` can be written over the version `base` of `path`. The
/// caller holds [`files::changing`].
fn checked(dir: &Path, path: &str, base: &str, text: &str) -> Result<Checked, Refusal> {
    let bad = |e| (StatusCode::BAD_REQUEST, e);
    let now = current(dir, path).map_err(bad)?;
    let done = |before: Option<String>, after: String, there| Checked {
        path: path.to_string(),
        before,
        after,
        there,
    };
    if let Some(is) = &now
        && versions::restored_text(text, is).is_ok_and(|t| t == *is)
    {
        return Ok(done(now.clone(), is.clone(), true));
    }
    if now.as_deref().map(files::fingerprint).unwrap_or_default() != base {
        return Err((
            StatusCode::CONFLICT,
            format!("{path} was changed after this was proposed; propose the change again"),
        ));
    }
    let after = versions::restored_text(text, now.as_deref().unwrap_or_default()).map_err(bad)?;
    if now.is_none() && library::new_file_name(path).ok().as_deref() != Some(path) {
        return Err(bad(format!("{path}: not a file name to write here")));
    }
    Ok(done(now, after, false))
}

fn put(dir: &Path, c: &Checked) -> Result<(), Refusal> {
    let bad = |e| (StatusCode::BAD_REQUEST, e);
    match &c.before {
        Some(_) => {
            let file = library::definition_path(dir, &c.path).map_err(bad)?;
            files::save_text(&file, &c.after).map_err(bad)
        }
        None => {
            let file = library::make_folders(dir, &c.path).map_err(bad)?;
            files::create_text(&file, &c.after).map_err(bad)
        }
    }
}

/// Undoes [`put`].
fn take_back(dir: &Path, c: &Checked) -> Result<(), String> {
    let path = dir.join(&c.path);
    match &c.before {
        Some(before) => files::save_text(&path, before),
        None => std::fs::remove_file(&path).map_err(|e| e.to_string()),
    }
}

/// Writes an approved change over the version it was made to; the file
/// before and after.
fn write(path: &str, base: &str, text: &str) -> Result<(Option<String>, String), Refusal> {
    let _changing = files::changing();
    let dir = base_dir();
    let c = checked(&dir, path, base, text)?;
    if !c.there {
        put(&dir, &c)?;
    }
    Ok((c.before, c.after))
}

/// A proposal of a batch: its path, base and text.
type Member = (String, String, String);

/// Writes every change of a batch, or none: each is checked, and the files
/// looked at with them, before the first is written.
fn write_batch(
    dir: &Path,
    members: &[Member],
    unchanged: &[(String, String)],
) -> Result<Vec<(Option<String>, String)>, Refusal> {
    let _changing = files::changing();
    for (path, version) in unchanged {
        let now = current(dir, path).map_err(|e| (StatusCode::BAD_REQUEST, e))?;
        if now.as_deref().map(files::fingerprint).unwrap_or_default() != *version {
            return Err((
                StatusCode::CONFLICT,
                format!("{path} was changed after this was proposed; propose the change again"),
            ));
        }
    }
    let all = members
        .iter()
        .map(|(path, base, text)| checked(dir, path, base, text))
        .collect::<Result<Vec<_>, _>>()?;
    for (n, c) in all.iter().enumerate() {
        if c.there {
            continue;
        }
        if let Err((status, e)) = put(dir, c) {
            let left: Vec<&str> = all[..n]
                .iter()
                .filter(|done| !done.there && take_back(dir, done).is_err())
                .map(|done| done.path.as_str())
                .collect();
            let e = if left.is_empty() {
                format!("{}: {e}; no file was changed", c.path)
            } else {
                format!(
                    "{}: {e}; these could not be put back: {}",
                    c.path,
                    left.join(", ")
                )
            };
            return Err((status, e));
        }
    }
    Ok(all.into_iter().map(|c| (c.before, c.after)).collect())
}

/// Marks an open proposal; false when it was decided already.
async fn decide(
    store: &Store,
    id: i64,
    from: &str,
    to: &str,
    by: Option<&str>,
) -> Result<bool, String> {
    sqlx::query("UPDATE proposals SET status = ?, decided_by = ?, decided_at = ? WHERE id = ? AND status = ?")
        .bind(to)
        .bind(by)
        .bind(now_millis() as i64)
        .bind(id)
        .bind(from)
        .execute(&store.pool)
        .await
        .map(|r| r.rows_affected() == 1)
        .map_err(|e| e.to_string())
}

/// [`decide`] for every change of a batch; false unless all were `from`.
async fn decide_batch(
    store: &Store,
    batch: i64,
    from: &str,
    to: &str,
    by: Option<&str>,
) -> Result<bool, String> {
    let err = |e: sqlx::Error| e.to_string();
    let mut tx = store.pool.begin().await.map_err(err)?;
    let changed = sqlx::query(
        "UPDATE proposals SET status = ?, decided_by = ?, decided_at = ? \
         WHERE batch = ? AND status = ?",
    )
    .bind(to)
    .bind(by)
    .bind(now_millis() as i64)
    .bind(batch)
    .bind(from)
    .execute(&mut *tx)
    .await
    .map_err(err)?
    .rows_affected();
    let all: i64 = sqlx::query_scalar("SELECT count(*) FROM proposals WHERE batch = ?")
        .bind(batch)
        .fetch_one(&mut *tx)
        .await
        .map_err(err)?;
    if changed != all as u64 {
        return Ok(false);
    }
    tx.commit().await.map_err(err)?;
    Ok(true)
}

/// Approves a whole batch, in the order of [`apply`].
async fn apply_batch(
    store: &Store,
    batch: i64,
    by: &str,
    p: Proposal,
) -> Result<Response, Response> {
    let failed = |e: sqlx::Error| server_error(e.to_string());
    let rows = sqlx::query("SELECT * FROM proposals WHERE batch = ? ORDER BY id")
        .bind(batch)
        .fetch_all(&store.pool)
        .await
        .map_err(failed)?;
    let unchanged: String =
        sqlx::query_scalar("SELECT unchanged FROM proposal_batches WHERE id = ?")
            .bind(batch)
            .fetch_one(&store.pool)
            .await
            .map_err(failed)?;
    let unchanged: Vec<(String, String)> =
        serde_json::from_str(&unchanged).map_err(|e| server_error(e.to_string()))?;
    let members: Vec<Member> = rows
        .iter()
        .map(|r| (r.get("path"), r.get("base"), r.get("text")))
        .collect();
    let paths: Vec<String> = members.iter().map(|m| m.0.clone()).collect();
    match decide_batch(store, batch, "open", "applying", Some(by)).await {
        Ok(true) => {}
        Ok(false) => return Err(conflict("it was decided already".into())),
        Err(e) => return Err(server_error(e)),
    }
    let done = tokio::task::spawn_blocking(move || write_batch(&base_dir(), &members, &unchanged))
        .await
        .unwrap_or_else(|e| Err((StatusCode::INTERNAL_SERVER_ERROR, e.to_string())));
    let (to, decider) = match done {
        Ok(_) => ("approved", Some(by)),
        Err(_) => ("open", None),
    };
    decide_batch(store, batch, "applying", to, decider)
        .await
        .map_err(server_error)?;
    match done {
        Ok(wrote) => {
            for (path, (before, after)) in paths.iter().zip(wrote) {
                versions::saved(path, before.as_deref(), &after, Some(&p.by), &p.how).await;
            }
            Ok(Json(serde_json::json!({ "path": p.path, "paths": paths })).into_response())
        }
        Err((status, e)) => Ok((status, Json(ApiError::new(e))).into_response()),
    }
}

fn conflict(e: String) -> Response {
    (StatusCode::CONFLICT, Json(ApiError::new(e))).into_response()
}

/// `POST /api/approvals/{id}/approve`
pub(crate) async fn approve(Extension(who): Extension<Who>, Id(id): Id<i64>) -> Response {
    let store = match need_store() {
        Ok(s) => s,
        Err(r) => return r,
    };
    let Some(user) = who.0.as_ref().filter(|u| u.admin) else {
        return (
            StatusCode::FORBIDDEN,
            Json(ApiError::new("only an administrator approves".to_string())),
        )
            .into_response();
    };
    let (p, base, text) = match found(store, id).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    if p.by.eq_ignore_ascii_case(&user.name) {
        return (
            StatusCode::FORBIDDEN,
            Json(ApiError::new(
                "another administrator has to approve your own change".to_string(),
            )),
        )
            .into_response();
    }
    let name = user.name.clone();
    // A task of its own: a browser that goes away does not stop it half way.
    let done = tokio::spawn(async move {
        if let Some(batch) = p.batch {
            return apply_batch(store, batch, &name, p).await;
        }
        let path = p.path.clone();
        let wrote = apply(store, id, &name, move || write(&path, &base, &text)).await?;
        match wrote {
            Ok((before, after)) => {
                versions::saved(&p.path, before.as_deref(), &after, Some(&p.by), &p.how).await;
                Ok(Json(serde_json::json!({ "path": p.path })).into_response())
            }
            Err((status, e)) => Ok((status, Json(ApiError::new(e))).into_response()),
        }
    })
    .await;
    match done {
        Ok(Ok(answer)) => answer,
        Ok(Err(r)) => r,
        Err(e) => server_error(e.to_string()),
    }
}

type Written = Result<(Option<String>, String), (StatusCode, String)>;

/// Writes an open proposal with `write` and records it as approved, in this
/// order (formal/tla/Approval.tla): it is `applying` until the file is
/// written, so that a stop on the way never leaves it as approved. A proposal
/// left so is open again when the history is next opened.
async fn apply(
    store: &Store,
    id: i64,
    by: &str,
    write: impl FnOnce() -> Written + Send + 'static,
) -> Result<Written, Response> {
    match decide(store, id, "open", "applying", Some(by)).await {
        Ok(true) => {}
        Ok(false) => return Err(conflict("it was decided already".into())),
        Err(e) => return Err(server_error(e)),
    }
    let done = tokio::task::spawn_blocking(write)
        .await
        .unwrap_or_else(|e| Err((StatusCode::INTERNAL_SERVER_ERROR, e.to_string())));
    let (to, by) = match done {
        Ok(_) => ("approved", Some(by)),
        // Nothing was written: it waits again.
        Err(_) => ("open", None),
    };
    decide(store, id, "applying", to, by)
        .await
        .map_err(server_error)?;
    Ok(done)
}

/// `POST /api/approvals/{id}/reject`; authors may withdraw their own.
pub(crate) async fn reject(Extension(who): Extension<Who>, Id(id): Id<i64>) -> Response {
    let store = match need_store() {
        Ok(s) => s,
        Err(r) => return r,
    };
    let by = who.0.as_ref().map(|u| u.name.as_str());
    let batch = match found(store, id).await {
        Ok((p, _, _)) => p.batch,
        Err(r) => return r,
    };
    let done = match batch {
        Some(b) => decide_batch(store, b, "open", "rejected", by).await,
        None => decide(store, id, "open", "rejected", by).await,
    };
    match done {
        Ok(true) => Json(serde_json::json!({ "rejected": id })).into_response(),
        Ok(false) => conflict("it was decided already".into()),
        Err(e) => server_error(e),
    }
}

#[cfg(test)]
#[path = "../tests/unit/approval_tests.rs"]
mod tests;
