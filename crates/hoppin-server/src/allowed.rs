//! Signing in, managing users and roles, and what users who are not
//! administrators may do: see, run and change the files in the folder that
//! their roles list, and see those runs.
//!
//! A run is always of the file as saved: a definition sent along could do
//! anything. Whoever may not see a definition learns nothing of it, not
//! even from an error. In a run they may give a value only for the
//! parameters a role names, and only plain ones (see [`check_value`]),
//! since a value is put into SQL, paths and commands as it is. What they
//! may change in a definition is in [`crate::edits`].

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use axum::Router;
use axum::extract::{Extension, Path as UrlPath, Query, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Json, Response};
use axum::routing::{delete, get, post};
use serde::{Deserialize, Serialize};

use crate::ai::mask::secrets;
use crate::approval;
use crate::auth::{self, Who};
use crate::history::mask_urls;
use crate::library::LastRun;
use crate::pipeline::{self, Pipeline, Problem};
use crate::run::{self, RunEntry, RunState};
use crate::users::{Allowed, Can, Refused, Role, Users, allowed};
use crate::{
    ApiError, Options, bad_request, base_dir, edits, files, secret, server_error, versions,
};

pub(crate) fn routes() -> Router<Options> {
    Router::new()
        .route("/api/me", get(me))
        .route("/api/sign-in", post(sign_in))
        .route("/api/sign-out", post(sign_out))
        .route("/api/password", post(change_password))
        .route("/api/users", get(users_list).post(users_save))
        .route("/api/users/{name}", delete(user_remove))
        .route("/api/users/{name}/password", post(user_new_password))
        .route("/api/roles", post(role_save))
        .route("/api/roles/{name}", delete(role_remove))
        .route("/api/allowed/workflows", get(workflows))
        .route("/api/allowed/file", get(open_file).post(save_file))
        .route("/api/allowed/preview", post(preview_file))
        .route("/api/allowed/run", post(run_file))
        .route("/api/allowed/runs", get(runs))
        .route("/api/allowed/runs/{id}", get(run_status))
        .route("/api/allowed/runs/{id}/cancel", post(run_cancel))
}

fn coded(status: StatusCode, code: &'static str, error: impl Into<String>) -> Response {
    let mut e = ApiError::new(error.into());
    e.code = Some(code);
    (status, Json(e)).into_response()
}

fn refused(r: Refused) -> Response {
    match r {
        Refused::Wrong => coded(
            StatusCode::FORBIDDEN,
            "wrong_password",
            "the name or the password is wrong",
        ),
        Refused::Wait(seconds) => {
            let mut e = ApiError::new(format!(
                "too many wrong passwords: try again in {seconds} seconds"
            ));
            e.code = Some("wait");
            e.params.insert("seconds", seconds.to_string());
            (StatusCode::TOO_MANY_REQUESTS, Json(e)).into_response()
        }
        Refused::Failed(e) => bad_request(e),
    }
}

/// The users, or the answer that none are kept.
fn kept(options: &Options) -> Result<&Arc<Users>, Box<Response>> {
    options.users.as_ref().ok_or_else(|| {
        Box::new(coded(
            StatusCode::BAD_REQUEST,
            "no_users",
            "no users yet: add an administrator with `hoppin users add NAME --admin`, then start hoppin serve again",
        ))
    })
}

#[derive(Serialize)]
struct Me {
    /// Whether people sign in here at all.
    users: bool,
    name: Option<String>,
    admin: bool,
    must_change: bool,
}

async fn me(State(o): State<Options>, Extension(who): Extension<Who>) -> Json<Me> {
    let users = o.users.is_some();
    Json(Me {
        users,
        admin: who.admin() && (!users || who.0.is_some()),
        must_change: who.0.as_ref().is_some_and(|u| u.must_change),
        name: who.0.map(|u| u.name),
    })
}

fn with_session(headers: &HeaderMap, session: &str) -> Response {
    (
        [
            (header::SET_COOKIE, auth::session_cookie(headers, session)),
            (header::CACHE_CONTROL, "no-store".to_string()),
        ],
        Json(serde_json::json!({ "ok": true })),
    )
        .into_response()
}

#[derive(Deserialize)]
struct SignIn {
    name: String,
    password: String,
}

async fn sign_in(State(o): State<Options>, headers: HeaderMap, Json(r): Json<SignIn>) -> Response {
    let users = match kept(&o) {
        Ok(u) => u,
        Err(e) => return *e,
    };
    match users.sign_in(&r.name, &r.password).await {
        Ok((_, session)) => with_session(&headers, &session),
        Err(e) => refused(e),
    }
}

async fn sign_out(State(o): State<Options>, headers: HeaderMap) -> Response {
    if let (Some(users), Some(session)) = (&o.users, auth::session(&headers))
        && let Err(e) = users.sign_out(&session).await
    {
        return server_error(e);
    }
    with_session(&headers, "")
}

#[derive(Deserialize)]
struct NewPassword {
    old: String,
    new: String,
}

async fn change_password(
    State(o): State<Options>,
    Extension(who): Extension<Who>,
    headers: HeaderMap,
    Json(r): Json<NewPassword>,
) -> Response {
    let users = match kept(&o) {
        Ok(u) => u,
        Err(e) => return *e,
    };
    let Some(user) = who.0 else {
        return coded(StatusCode::UNAUTHORIZED, "sign_in", "sign in first");
    };
    match users.change_own(&user.name, &r.old, &r.new).await {
        Ok(session) => with_session(&headers, &session),
        Err(e) => refused(e),
    }
}

// For administrators.

async fn users_list(State(o): State<Options>) -> Response {
    let users = match kept(&o) {
        Ok(u) => u,
        Err(e) => return *e,
    };
    match (users.list().await, users.roles().await) {
        (Ok(users), Ok(roles)) => {
            Json(serde_json::json!({ "users": users, "roles": roles })).into_response()
        }
        (Err(e), _) | (_, Err(e)) => server_error(e),
    }
}

#[derive(Deserialize)]
struct SaveUser {
    name: String,
    #[serde(default)]
    admin: bool,
    #[serde(default)]
    roles: Vec<String>,
    /// Add the user; else change one.
    #[serde(default)]
    new: bool,
}

/// Adds a user (answers their first password, shown once) or changes one.
async fn users_save(State(o): State<Options>, Json(r): Json<SaveUser>) -> Response {
    let users = match kept(&o) {
        Ok(u) => u,
        Err(e) => return *e,
    };
    let done = async {
        if !r.new {
            users.change(&r.name, r.admin, &r.roles).await?;
            return Ok(None);
        }
        let password = crate::users::new_password()?;
        users.add(&r.name, r.admin, &r.roles, &password).await?;
        Ok::<_, String>(Some(password))
    };
    match done.await {
        Ok(password) => given_password(password),
        Err(e) => bad_request(e),
    }
}

fn given_password(password: Option<String>) -> Response {
    (
        [(header::CACHE_CONTROL, "no-store")],
        Json(serde_json::json!({ "password": password })),
    )
        .into_response()
}

/// Gives a user a new first password, for one who forgot theirs.
async fn user_new_password(State(o): State<Options>, UrlPath(name): UrlPath<String>) -> Response {
    let users = match kept(&o) {
        Ok(u) => u,
        Err(e) => return *e,
    };
    let done = async {
        let password = crate::users::new_password()?;
        users.set_password(&name, &password, true).await?;
        Ok::<_, String>(password)
    };
    match done.await {
        Ok(password) => given_password(Some(password)),
        Err(e) => bad_request(e),
    }
}

fn done(r: Result<(), String>) -> Response {
    match r {
        Ok(()) => Json(serde_json::json!({ "ok": true })).into_response(),
        Err(e) => bad_request(e),
    }
}

async fn user_remove(State(o): State<Options>, UrlPath(name): UrlPath<String>) -> Response {
    match kept(&o) {
        Ok(users) => done(users.remove(&name).await),
        Err(e) => *e,
    }
}

async fn role_save(State(o): State<Options>, Json(role): Json<Role>) -> Response {
    match kept(&o) {
        Ok(users) => done(users.save_role(&role).await),
        Err(e) => *e,
    }
}

async fn role_remove(State(o): State<Options>, UrlPath(name): UrlPath<String>) -> Response {
    match kept(&o) {
        Ok(users) => done(users.remove_role(&name).await),
        Err(e) => *e,
    }
}

// For everyone who signed in.

/// What the sender may do.
enum Scope {
    All,
    Roles(Vec<Role>),
}

impl Scope {
    async fn of(o: &Options, who: &Who) -> Result<Scope, Box<Response>> {
        match (&who.0, &o.users) {
            (Some(user), Some(users)) if !user.admin => users
                .roles_of(user)
                .await
                .map(Scope::Roles)
                .map_err(|e| Box::new(server_error(e))),
            _ => Ok(Scope::All),
        }
    }

    fn all(&self) -> bool {
        matches!(self, Scope::All)
    }

    fn on(&self, path: &str) -> Allowed {
        match self {
            Scope::All => Allowed {
                can: Can::ALL,
                parameters: Vec::new(),
                trusted: true,
            },
            Scope::Roles(roles) => allowed(roles, path),
        }
    }

    /// The parameters of `p`, saved at `path`, that may be given in a run.
    fn parameters(&self, path: &str, p: &Pipeline) -> Vec<(String, String)> {
        let names = self.on(path).parameters;
        let hidden = secrets(p);
        p.parameters
            .iter()
            .filter(|(k, _)| self.all() || names.contains(k))
            .filter(|(k, _)| !secret::is_password(k))
            // Nor one whose value holds a password, such as an address.
            .filter(|(_, v)| self.all() || edits::hide_text(v, &hidden) == *v)
            .cloned()
            .collect()
    }
}

/// A file as listed: without steps, which only those who may see the
/// definition learn.
#[derive(Serialize)]
struct Workflow {
    path: String,
    name: String,
    description: String,
    tags: Vec<String>,
    kind: String,
    /// Milliseconds since 1970.
    modified: u64,
    /// Of the runs the sender may see.
    last_run: Option<LastRun>,
    can: Can,
    /// Name and default of each parameter that may be given in a run.
    parameters: Vec<(String, String)>,
    /// Why it cannot run.
    problem: Option<String>,
    running: bool,
}

/// Hoppin definitions in `base` the sender may do something with, as
/// `/`-separated paths.
fn covered(base: &Path, scope: &Scope) -> Vec<String> {
    let mut found = Vec::new();
    files::candidates_all(base, &mut found);
    found
        .iter()
        .filter_map(|p| p.strip_prefix(base).ok())
        .map(|p| {
            p.components()
                .map(|c| c.as_os_str().to_string_lossy())
                .collect::<Vec<_>>()
                .join("/")
        })
        .filter(|p| p.to_ascii_lowercase().ends_with(".toml") && scope.on(p).can.any())
        .collect()
}

async fn workflows(State(o): State<Options>, Extension(who): Extension<Who>) -> Response {
    let scope = match Scope::of(&o, &who).await {
        Ok(s) => s,
        Err(e) => return *e,
    };
    let mut last = HashMap::new();
    // Only runs of the file itself: one known by its name alone could be of
    // a file the sender may not know of.
    for r in run::latest().await {
        if let Some(file) = &r.file {
            last.entry(file.clone()).or_insert_with(|| LastRun::of(&r));
        }
    }
    let list = tokio::task::spawn_blocking(move || {
        let base = base_dir();
        covered(&base, &scope)
            .into_iter()
            .filter_map(|path| {
                let found = files::describe(&base, &base.join(&path))?;
                let read = files::open(&base, &path).ok()?.pipeline;
                let readable = read.is_some();
                let p = read.unwrap_or_default();
                let hidden = if scope.all() { Vec::new() } else { secrets(&p) };
                let can = scope.on(&path).can;
                Some(Workflow {
                    parameters: if can.run {
                        scope.parameters(&path, &p)
                    } else {
                        Vec::new()
                    },
                    running: run::file_running(&path),
                    last_run: last.remove(&path).filter(|_| can.view || can.run),
                    tags: found
                        .tags
                        .iter()
                        .map(|t| edits::hide_text(t, &hidden))
                        .collect(),
                    modified: found.modified,
                    path,
                    name: found.name,
                    description: edits::hide_text(&found.description, &hidden),
                    kind: found.kind,
                    can,
                    problem: found.problem.map(|p| {
                        // Without a definition its secrets are not known.
                        if can.view && (readable || scope.all()) {
                            edits::hide_text(&p, &hidden)
                        } else {
                            "the definition has a mistake".into()
                        }
                    }),
                })
            })
            .collect::<Vec<_>>()
    })
    .await;
    match list {
        Ok(l) => Json(l).into_response(),
        Err(e) => server_error(e.to_string()),
    }
}

/// A saved definition the sender may use.
struct Saved {
    path: String,
    pipeline: Pipeline,
    problem: Option<Problem>,
    /// Fingerprint of the file's text.
    version: String,
    allowed: Allowed,
    /// The sender sees secrets and may change everything.
    all: bool,
    /// What they do not see, for others.
    hidden: Vec<String>,
    may_give: Vec<(String, String)>,
}

impl Saved {
    /// A message about the definition, without its secrets.
    fn bad(&self, message: String) -> No {
        No::Bad(edits::hide_text(&message, &self.hidden))
    }
}

/// Why a file is not used.
enum No {
    /// Not allowed, or no such file (not said which).
    Closed(String),
    Bad(String),
    Changed,
}

impl From<No> for Response {
    fn from(no: No) -> Response {
        match no {
            No::Closed(path) => coded(
                StatusCode::FORBIDDEN,
                "not_allowed",
                format!("you may not do this with {path}, or it does not exist"),
            ),
            No::Bad(e) => bad_request(e),
            No::Changed => coded(
                StatusCode::CONFLICT,
                "changed",
                "someone else changed this file since you opened it: open it again",
            ),
        }
    }
}

/// Reads `path` if `may` says so. Only a path exactly as listed (no links,
/// `..` or other spellings), and only a definition.
fn saved(scope: &Scope, path: &str, may: fn(Can) -> bool) -> Result<Saved, No> {
    let base = base_dir();
    let allowed = scope.on(path);
    if !may(allowed.can) || !covered(&base, scope).iter().any(|p| p == path) {
        return Err(No::Closed(path.into()));
    }
    let text =
        std::fs::read_to_string(base.join(path)).map_err(|e| No::Bad(format!("{path}: {e}")))?;
    if !files::is_definition(&text) {
        return Err(No::Closed(path.into()));
    }
    let answer = pipeline::parse_text(&text);
    let Some(p) = answer.pipeline else {
        // The message can quote a secret, not known without a definition.
        let why = answer.problem.map(|p| p.message).unwrap_or_default();
        return Err(No::Bad(if scope.all() {
            format!("{path}: {why}")
        } else {
            format!("{path}: the definition has a mistake")
        }));
    };
    let hidden = if scope.all() { Vec::new() } else { secrets(&p) };
    Ok(Saved {
        path: path.into(),
        version: files::fingerprint(&text),
        may_give: scope.parameters(path, &p),
        problem: answer.problem.map(|mut p| {
            p.message = edits::hide_text(&p.message, &hidden);
            p
        }),
        hidden,
        pipeline: p,
        allowed,
        all: scope.all(),
    })
}

/// Runs `f` on a thread that may block.
async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, No> + Send + 'static,
) -> Result<T, Box<Response>> {
    match tokio::task::spawn_blocking(f).await {
        Ok(r) => r.map_err(|no| Box::new(no.into())),
        Err(e) => Err(Box::new(server_error(e.to_string()))),
    }
}

#[derive(Deserialize)]
struct FileQuery {
    path: String,
}

#[derive(Serialize)]
struct Opened {
    path: String,
    version: String,
    pipeline: Pipeline,
    problem: Option<Problem>,
    can: Can,
    /// Files, connections and commands may be changed too.
    trusted: bool,
    /// Without that: the step types that may be added and changed.
    free: &'static [&'static str],
    /// Why it cannot be changed although the role says so.
    closed: Option<String>,
}

async fn open_file(
    State(o): State<Options>,
    Extension(who): Extension<Who>,
    Query(q): Query<FileQuery>,
) -> Response {
    let scope = match Scope::of(&o, &who).await {
        Ok(s) => s,
        Err(e) => return *e,
    };
    match blocking(move || saved(&scope, &q.path, |c| c.view)).await {
        Ok(s) => Json(Opened {
            closed: (s.allowed.can.edit && !s.allowed.trusted)
                .then(|| edits::open_to_changes(&s.pipeline).err())
                .flatten(),
            free: edits::free_types(&s.pipeline),
            pipeline: if s.all {
                s.pipeline
            } else {
                edits::shown(&s.pipeline)
            },
            path: s.path,
            version: s.version,
            problem: s.problem,
            can: s.allowed.can,
            trusted: s.allowed.trusted,
        })
        .into_response(),
        Err(e) => *e,
    }
}

/// `new`, sent for the file `s`, as it may be used.
fn accepted(s: &Saved, new: &Pipeline) -> Result<Pipeline, No> {
    if s.all {
        return Ok(new.clone());
    }
    let p = edits::restored(&s.pipeline, new).map_err(|e| s.bad(e))?;
    // Judged as it will be read: a setting is TOML text, which could hold
    // a line break and another step, or `$` written as an escape.
    let written = pipeline::compose(&p);
    if let Some(problem) = written.problem {
        return Err(s.bad(problem.message));
    }
    let read = pipeline::parse_text(&written.toml);
    let p = read
        .pipeline
        .ok_or_else(|| No::Bad("the definition cannot be read back".into()))?;
    if !s.allowed.trusted {
        edits::check(&s.pipeline, &p).map_err(|e| s.bad(e))?;
    }
    Ok(p)
}

#[derive(Deserialize)]
struct SaveFile {
    path: String,
    /// The version that was opened.
    version: String,
    pipeline: Pipeline,
}

async fn save_file(
    State(o): State<Options>,
    Extension(who): Extension<Who>,
    Json(r): Json<SaveFile>,
) -> Response {
    let scope = match Scope::of(&o, &who).await {
        Ok(s) => s,
        Err(e) => return *e,
    };
    let rules = match approval::rules(&who).await {
        Ok(r) => r,
        Err(e) => return server_error(e),
    };
    // One at a time, so the version compared is the one replaced.
    let saved = blocking(move || {
        let _changing = files::changing();
        let s = saved(&scope, &r.path, |c| c.edit)?;
        if s.version != r.version {
            return Err(No::Changed);
        }
        let answer = pipeline::compose(&accepted(&s, &r.pipeline)?);
        if let Some(problem) = answer.problem {
            return Err(s.bad(problem.message));
        }
        let file = base_dir().join(&s.path);
        let before = std::fs::read_to_string(&file).ok();
        let waits = rules.covers(&s.path);
        if !waits {
            files::save_text(&file, &answer.toml).map_err(No::Bad)?;
        }
        Ok((
            waits,
            files::fingerprint(&answer.toml),
            approval::Change {
                path: s.path,
                before,
                after: answer.toml,
                how: "saved",
            },
        ))
    });
    match saved.await {
        Ok((true, _, change)) => approval::proposed(&change, &who).await,
        Ok((false, version, change)) => {
            let by = who.0.as_ref().map(|u| u.name.as_str());
            versions::saved(
                &change.path,
                change.before.as_deref(),
                &change.after,
                by,
                change.how,
            )
            .await;
            Json(serde_json::json!({ "version": version })).into_response()
        }
        Err(e) => *e,
    }
}

#[derive(Deserialize)]
struct PreviewFile {
    path: String,
    pipeline: Pipeline,
    step: String,
}

/// The rows a step of a changed definition sends on. It reads the inputs,
/// so it takes the right to run as well.
async fn preview_file(
    State(o): State<Options>,
    Extension(who): Extension<Who>,
    Json(r): Json<PreviewFile>,
) -> Response {
    let scope = match Scope::of(&o, &who).await {
        Ok(s) => s,
        Err(e) => return *e,
    };
    let answer = blocking(move || {
        let s = saved(&scope, &r.path, |c| c.edit && c.run)?;
        let p = accepted(&s, &r.pipeline)?;
        let secrets = secret::fill(&p, &[]);
        let mut answer = run::preview(&p, &r.step, &secrets, &base_dir());
        if let Some(problem) = answer.problem.as_mut().filter(|_| !s.all) {
            let mut hidden = s.hidden;
            hidden.extend(secrets.into_iter().map(|(_, v)| v));
            problem.message = edits::hide_text(&mask_urls(&problem.message), &hidden);
        }
        Ok(answer)
    });
    match answer.await {
        Ok(a) => Json(a).into_response(),
        Err(e) => *e,
    }
}

/// Refuses values that could be more than a value where the definition
/// puts them: in SQL, a path, a command or another `${...}`.
fn check_value(name: &str, value: &str) -> Result<(), String> {
    let plain = |c: char| c.is_alphanumeric() || matches!(c, '-' | '_' | '.' | ':' | ',');
    if value.chars().count() > 200 {
        Err(format!("{name}: the value is longer than 200 characters"))
    } else if let Some(c) = value.chars().find(|c| !plain(*c)) {
        Err(format!(
            "{name}: `{c}` is not allowed; use letters, digits, - _ . : and ,"
        ))
    } else if value.contains("..") || value.contains("--") || value.starts_with('-') {
        Err(format!(
            "{name}: the value may not start with `-` or contain `..` or `--`"
        ))
    } else {
        Ok(())
    }
}

#[derive(Deserialize)]
struct RunFile {
    path: String,
    #[serde(default)]
    parameters: Vec<(String, String)>,
}

async fn run_file(
    State(o): State<Options>,
    Extension(who): Extension<Who>,
    Json(r): Json<RunFile>,
) -> Response {
    let scope = match Scope::of(&o, &who).await {
        Ok(s) => s,
        Err(e) => return *e,
    };
    let path = r.path.clone();
    let s = match blocking(move || saved(&scope, &path, |c| c.run)).await {
        Ok(s) => s,
        Err(e) => return *e,
    };
    if let Some(problem) = s.problem {
        return bad_request(if s.allowed.can.view {
            problem.message
        } else {
            format!("{}: the definition has a mistake", r.path)
        });
    }
    for (k, v) in &r.parameters {
        if !s.may_give.iter().any(|(n, _)| n == k) {
            return coded(
                StatusCode::FORBIDDEN,
                "not_allowed",
                format!("you may not give a value for {k}"),
            );
        }
        if let Err(e) = check_value(k, v) {
            return bad_request(e);
        }
    }
    // Two clicks, or two people, do not run the same file at once.
    static STARTING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let _starting = STARTING.lock().await;
    if run::file_running(&r.path) {
        return coded(
            StatusCode::CONFLICT,
            "running",
            format!("{} is already running", r.path),
        );
    }
    let id = run::start_file(s.pipeline, r.parameters, base_dir(), r.path).await;
    Json(serde_json::json!({ "id": id })).into_response()
}

/// A run as shown to someone who may see or run its file: how it went,
/// without the definition, its paths or the rejected rows.
#[derive(Serialize)]
struct Run {
    id: u64,
    name: String,
    file: String,
    started_at: u64,
    started_by: Option<String>,
    done: bool,
    ok: bool,
    state: Option<RunState>,
    millis: u64,
    read: u64,
    written: u64,
    rejected: u64,
    /// Why it failed, for those who may see the definition.
    problem: Option<String>,
    /// The sender may stop it.
    can_cancel: bool,
}

/// Runs shown.
const SHOWN: usize = 50;
/// Runs searched for them.
const SEARCHED: usize = 1000;

fn may_cancel(who: &Who, r: &RunEntry) -> bool {
    !r.done && (who.admin() || who.0.as_ref().map(|u| &u.name) == r.started_by.as_ref())
}

/// The message of a run of `file`, without the secrets of the definition.
fn told(scope: &Scope, file: Option<&str>, message: String) -> String {
    if scope.all() {
        return message;
    }
    let hidden = file
        .and_then(|f| std::fs::read_to_string(base_dir().join(f)).ok())
        .and_then(|text| pipeline::parse_text(&text).pipeline)
        .map(|p| secrets(&p))
        .unwrap_or_default();
    edits::hide_text(&mask_urls(&message), &hidden)
}

async fn seen(o: &Options, who: &Who, id: Option<u64>) -> Result<Vec<Run>, Box<Response>> {
    let scope = Scope::of(o, who).await?;
    Ok(run::of_files(SEARCHED, id)
        .await
        .into_iter()
        .filter_map(|r| {
            let can = scope.on(r.file.as_deref()?).can;
            (can.view || can.run).then_some((r, can))
        })
        .take(SHOWN)
        .map(|(r, can)| Run {
            can_cancel: may_cancel(who, &r),
            id: r.id,
            name: r.name,
            file: r.file.clone().unwrap_or_default(),
            started_at: r.started_at,
            started_by: r.started_by,
            done: r.done,
            ok: r.ok,
            state: r.state,
            millis: r.millis,
            read: r.read,
            written: r.written,
            rejected: r.rejected,
            // The message can quote the definition.
            problem: r
                .problem
                .filter(|_| can.view)
                .map(|p| told(&scope, r.file.as_deref(), p.message)),
        })
        .collect())
}

async fn runs(State(o): State<Options>, Extension(who): Extension<Who>) -> Response {
    match seen(&o, &who, None).await {
        Ok(l) => Json(l).into_response(),
        Err(e) => *e,
    }
}

fn no_run(id: u64) -> Response {
    (
        StatusCode::NOT_FOUND,
        Json(ApiError::new(format!("no run {id}"))),
    )
        .into_response()
}

async fn run_status(
    State(o): State<Options>,
    Extension(who): Extension<Who>,
    UrlPath(id): UrlPath<u64>,
) -> Response {
    match seen(&o, &who, Some(id)).await {
        Ok(l) => match l.into_iter().next() {
            Some(r) => Json(r).into_response(),
            None => no_run(id),
        },
        Err(e) => *e,
    }
}

/// Stops a run the sender started (an administrator: any).
async fn run_cancel(
    State(o): State<Options>,
    Extension(who): Extension<Who>,
    UrlPath(id): UrlPath<u64>,
) -> Response {
    match seen(&o, &who, Some(id)).await {
        Ok(l) => match l.first() {
            Some(r) if r.can_cancel => {
                Json(serde_json::json!({ "cancelled": run::cancel(id) })).into_response()
            }
            Some(_) => coded(
                StatusCode::FORBIDDEN,
                "not_allowed",
                "only the one who started a run, or an administrator, can stop it",
            ),
            None => no_run(id),
        },
        Err(e) => *e,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_plain_values_are_taken() {
        for ok in ["", "202611", "2026-11-01", "東京", "a_b.c", "12:30", "1,2"] {
            assert!(check_value("X", ok).is_ok(), "{ok}");
        }
        for bad in [
            "1 or 1", "x'y", "../x", "a..b", "a/b", "a\\b", "${HOME}", "a;b", "--x", "-rf", "1--",
            "$(x)", "a\nb", "%PATH%",
        ] {
            assert!(check_value("X", bad).is_err(), "{bad}");
        }
    }
}
