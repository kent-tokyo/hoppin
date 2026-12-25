//! Local web UI and HTTP API (Axum).
//!
//! The UI is built from `web/` into `ui-dist/` and embedded in the binary,
//! so `hoppin serve` needs nothing else on disk. Without a built UI the
//! server still answers the API and shows a short page saying how to
//! build it.
//!
//! The API is a thin layer over the other crates:
//!
//! - `POST /api/compare-csv`: stream two CSV files for field or key comparison
//! - `GET  /api/health`: version
//! - `GET /api/ai/status`, `POST /api/ai/key`, `GET /api/ai/models`,
//!   `POST /api/ai/chat`: the AI chat of the editor (see [`ai`])
//! - `POST /api/verify-migration` (`{path}`): run a `verify-migration`
//!   checks file in the folder `hoppin serve` was started in
//! - `GET  /metrics`: process-local Prometheus run metrics
//! - `POST /api/inspect?name=<file name>[&encoding=..][&lang=..][&delimiter=..]`
//!   with the file as the request body: what `hoppin inspect` reports,
//!   plus the column names and the first rows for a preview
//! - `POST /api/excel?name=<file name>[&sheet=..][&header=..][&header_rows=..][&range=..][&lang=..]`
//!   with a spreadsheet as the request body: the same for one sheet, plus
//!   the raw top-left corner of the sheet (see [`excel`])
//! - `GET  /api/pipeline/steps`: step types and their settings
//! - `POST /api/pipeline/parse` (definition file text),
//!   `POST /api/pipeline/compose` (the editor's model as JSON) and
//!   `POST /api/pipeline/import-hop?name=<file name>` (an Apache Hop
//!   `.hpl` or `.hwf` file): the pipeline editor (see [`pipeline`])
//! - `POST /api/pipeline/column-lineage` (`{pipeline, step, column}`):
//!   conservative definition-level value dependencies, without reading data
//! - `GET /api/pipeline/files?q=WORDS`: pipelines and workflows in the
//!   folder `hoppin serve` was started in, searched; `GET
//!   /api/pipeline/file?path=REL`: one of them, opened (see [`files`])
//! - `POST /api/pipeline/preview` (`{pipeline, step}`) and
//!   `POST /api/pipeline/run` (`{pipeline, secrets}`; answers `{id}`, then
//!   `GET /api/pipeline/run/{id}` gives the counts so far and, once
//!   done, how it ended): run from the editor, with
//!   relative paths read from the folder `hoppin serve` was started in
//!   (see [`run`]); `secrets` are values typed in the editor and never
//!   saved (passwords), given like `--param`
//! - `POST /api/pipeline/cache`, `POST /api/pipeline/preview-cached`,
//!   `DELETE /api/pipeline/cache`: one bounded, in-memory input snapshot
//!   and read-only reruns of its selected step (see [`run`])
//! - `GET /api/pipeline/runs`: `{runs, store}`, past runs newest first,
//!   from the history file `hoppin serve` keeps (`store`: its path and
//!   retention) or, without one, since it started;
//!   `GET /api/pipeline/runs/{id}`: the pipeline a run ran;
//!   `POST /api/pipeline/runs/{id}/again` (`{secrets}`): run it again;
//!   `POST /api/pipeline/runs/{id}/resume` (`{secrets}`): run a workflow
//!   again from the action that failed;
//!   `GET /api/pipeline/runs/{id}/rejected`: the rows its steps rejected
//!   (CSV); `POST /api/pipeline/run/{id}/cancel`: stop a run, writing
//!   nothing
//! - `GET /api/connections`, `POST /api/connections`,
//!   `DELETE /api/connections/{name}`: connections saved for reuse, with
//!   passwords in the operating system's credential store (see
//!   [`connections`], [`secret`])
//! - `GET  /api/ready`: readiness and local history availability
//! - `GET /api/schedules`, `POST /api/schedules` (add or change),
//!   `GET /api/schedules/{id}` (its pipeline), `DELETE /api/schedules/{id}`:
//!   runs `hoppin serve` starts on a timetable (see [`schedule`])
//! - `POST /api/schedules/preview` (`{when}`): the next 5 starts
//! - `GET /api/me`, `POST /api/sign-in` (`{name, password}`),
//!   `POST /api/sign-out`, `POST /api/password` (`{old, new}`), and for
//!   administrators `GET`/`POST /api/users`, `DELETE /api/users/{name}`,
//!   `POST /api/users/{name}/password`, `POST /api/roles`,
//!   `DELETE /api/roles/{name}`: who may do what (see [`users`])
//! - `GET /api/allowed/workflows`, `GET /api/allowed/file?path=REL`,
//!   `POST /api/allowed/file` (`{path, version, pipeline}`: save),
//!   `POST /api/allowed/preview` (`{path, pipeline, step}`),
//!   `POST /api/allowed/run` (`{path, parameters}`), `GET
//!   /api/allowed/runs`, `GET /api/allowed/runs/{id}`, `POST
//!   /api/allowed/runs/{id}/cancel`: seeing, changing and running the files
//!   a user's roles list, for users who are not administrators (see
//!   [`allowed`])
//! - `POST /api/db/test` (`{url, parameters, secrets}`): connects and
//!   lists the tables (see [`db`])
//!
//! Requests must be addressed to `localhost` or an IP address (not to
//! another name that points here), and bodies with JSON need the JSON
//! content type, so other web sites cannot use the API.

pub mod ai;
mod allowed;
pub mod auth;
mod column_lineage;
mod compare_csv;
pub mod connections;
pub mod cron;
pub mod db;
mod edits;
pub mod excel;
pub mod files;
pub mod history;
mod http_logging;
pub mod messages;
mod metrics;
pub mod pipeline;
mod readiness;
mod reject_sessions;
pub mod replace;
pub mod run;
pub mod schedule;
mod schedule_notify;
pub mod secret;
pub mod unit_tests;
pub mod users;
mod verify;

use std::fs::File;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};

use axum::Router;
use axum::body::Body;
use axum::extract::{Query, State};
use axum::http::{StatusCode, Uri, header};
use axum::response::{IntoResponse, Json, Response};
use axum::routing::{get, post};
use hoppin_csv::{CsvOptions, CsvReader, Inspection, Row};
use hoppin_encoding::{LangHint, TextEncoding};
use http_body_util::BodyExt as _;
use rust_embed::RustEmbed;
use serde::{Deserialize, Serialize};

/// Rows returned for the preview table.
pub const PREVIEW_ROWS: usize = 200;

#[derive(RustEmbed)]
#[folder = "ui-dist/"]
#[allow_missing = true]
struct Ui;

/// The router with the API and the embedded UI.
#[derive(Clone, Default)]
pub struct Options {
    pub planner: Option<replace::Planner>,
    pub any_host: bool,
    /// Asked of every API request (see [`auth`]).
    pub token: Option<String>,
    /// Asks for a name and a password instead (see [`users`]).
    pub users: Option<std::sync::Arc<users::Users>>,
    /// Runs a `verify-migration` checks file (the CLI provides it).
    pub verifier: Option<Verifier>,
    /// Turns the AI chat off (`hoppin serve --no-ai`).
    pub no_ai: bool,
    /// Other addresses for the AI services.
    pub ai_urls: ai::Urls,
}

/// Runs the checks file at a path and returns its report.
pub type Verifier =
    std::sync::Arc<dyn Fn(&Path) -> Result<serde_json::Value, String> + Send + Sync>;

pub fn router() -> Router {
    router_with(Options::default())
}

pub fn router_with(options: Options) -> Router {
    router_with_history(options, false)
}

fn router_with_history(options: Options, history_required: bool) -> Router {
    let any_host = options.any_host;
    let access = match (&options.users, &options.token) {
        (Some(users), _) => auth::Access::Users(users.clone()),
        (None, Some(token)) => auth::Access::Token(token.as_str().into()),
        (None, None) => auth::Access::Open,
    };
    let reject_sessions = std::sync::Arc::new(reject_sessions::Registry::default());
    let verifier = options.verifier.clone();
    Router::new()
        .merge(allowed::routes())
        .route("/api/recovery/sessions", post(reject_sessions::open))
        .route(
            "/api/recovery/sessions/{id}",
            get(reject_sessions::page).delete(reject_sessions::close),
        )
        .route(
            "/api/recovery/sessions/{id}/validate",
            post(reject_sessions::validate),
        )
        .route(
            "/api/recovery/sessions/{id}/execute",
            post(reject_sessions::execute),
        )
        .route(
            "/api/recovery/sessions/{id}/status",
            get(reject_sessions::status),
        )
        .route("/api/replace/files", post(replace_files))
        .route("/api/replace/plan", post(replace_plan))
        .route("/api/health", get(health))
        .route("/metrics", get(metrics::scrape))
        .route(
            "/api/compare-csv",
            post(compare_csv::compare).layer(axum::extract::DefaultBodyLimit::disable()),
        )
        .route(
            "/api/verify-migration",
            post(move |Json(request): Json<verify::Request>| {
                verify::run(verifier.clone(), request)
            }),
        )
        .route("/api/ai/status", get(ai::status))
        .route("/api/ai/key", post(ai::set_key))
        .route("/api/ai/models", get(ai::models))
        .route(
            "/api/ai/chat",
            post(ai::chat).layer(axum::extract::DefaultBodyLimit::max(16 * 1024 * 1024)),
        )
        .route("/api/inspect", post(inspect))
        .route("/api/excel", post(excel_preview))
        .route("/api/pipeline/steps", get(pipeline_steps))
        .route("/api/pipeline/parse", post(pipeline_parse))
        .route("/api/pipeline/compose", post(pipeline_compose))
        .route(
            "/api/pipeline/column-lineage",
            post(pipeline_column_lineage),
        )
        .route("/api/pipeline/import-hop", post(pipeline_import_hop))
        .route("/api/pipeline/preview", post(pipeline_preview))
        .route(
            "/api/pipeline/cache",
            post(pipeline_cache).delete(pipeline_cache_clear),
        )
        .route(
            "/api/pipeline/preview-cached",
            post(pipeline_preview_cached),
        )
        .route("/api/pipeline/debug", post(pipeline_debug_start))
        .route("/api/pipeline/debug/{id}", get(pipeline_debug_status))
        .route(
            "/api/pipeline/debug/{id}/resume",
            post(pipeline_debug_resume),
        )
        .route(
            "/api/pipeline/debug/{id}/cancel",
            post(pipeline_debug_cancel),
        )
        .route("/api/pipeline/run", post(pipeline_run))
        .route("/api/pipeline/run/{id}", get(pipeline_run_status))
        .route("/api/pipeline/run/{id}/cancel", post(pipeline_run_cancel))
        .route("/api/pipeline/runs", get(pipeline_runs))
        .route("/api/pipeline/runs/export", get(pipeline_runs_export))
        .route("/api/pipeline/runs/{id}", get(pipeline_of_run))
        .route("/api/pipeline/files", get(pipeline_files))
        .route("/api/pipeline/file", get(pipeline_file))
        .route("/api/pipeline/runs/{id}/again", post(pipeline_run_again))
        .route("/api/pipeline/runs/{id}/resume", post(pipeline_run_resume))
        .route(
            "/api/pipeline/runs/{id}/rejected",
            get(pipeline_run_rejected),
        )
        .route("/api/db/test", post(db_test))
        .route(
            "/api/connections",
            get(connections_list).post(connections_save),
        )
        .route(
            "/api/connections/{name}",
            axum::routing::delete(connection_delete),
        )
        .route("/api/schedules", get(schedules_list).post(schedules_save))
        .route("/api/schedules/preview", post(schedules_preview))
        .route(
            "/api/schedules/{id}",
            get(schedule_pipeline).delete(schedule_delete),
        )
        .route("/api/tests", get(tests_list))
        .route("/api/tests/run", post(tests_run))
        .route(
            "/api/ready",
            get(move || readiness::response(history_required)),
        )
        .fallback(static_file)
        .with_state(options)
        .layer(axum::Extension(reject_sessions))
        .layer(axum::middleware::from_fn_with_state(access, auth::protect))
        .layer(axum::middleware::from_fn_with_state(
            any_host,
            local_host_only,
        ))
        .layer(axum::middleware::from_fn(auth::security_headers))
        .layer(axum::middleware::from_fn_with_state(
            http_logging::config(),
            http_logging::middleware,
        ))
}

/// Answers only requests addressed to `localhost` or an IP address. A web
/// page on another site could otherwise point its own name at this
/// computer (DNS rebinding) and use the API, which runs pipelines.
async fn local_host_only(
    State(any_host): State<bool>,
    req: axum::extract::Request,
    next: axum::middleware::Next,
) -> Response {
    let host = req
        .headers()
        .get(header::HOST)
        .and_then(|h| h.to_str().ok())
        .map(str::to_string);
    if let Some(host) = host
        && (!is_local_host(&host) || (!any_host && !is_loopback_host(&host)))
    {
        return (
            StatusCode::FORBIDDEN,
            "hoppin answers only on localhost or an IP address",
        )
            .into_response();
    }
    next.run(req).await
}

fn is_loopback_host(host: &str) -> bool {
    if let Ok(ip) = host.parse::<std::net::IpAddr>() {
        return ip.is_loopback();
    }
    let name = if let Some(rest) = host.strip_prefix('[') {
        rest.split(']').next().unwrap_or_default()
    } else {
        host.rsplit_once(':').map_or(host, |(name, _)| name)
    };
    name.eq_ignore_ascii_case("localhost")
        || name
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback())
}

fn is_local_host(host: &str) -> bool {
    let name = if let Some(rest) = host.strip_prefix('[') {
        // [::1]:4580
        return rest
            .split(']')
            .next()
            .is_some_and(|ip| ip.parse::<std::net::Ipv6Addr>().is_ok());
    } else {
        host.rsplit_once(':').map_or(host, |(n, port)| {
            if port.chars().all(|c| c.is_ascii_digit()) {
                n
            } else {
                host
            }
        })
    };
    name.eq_ignore_ascii_case("localhost") || name.parse::<std::net::IpAddr>().is_ok()
}

/// Serves until the process ends.
pub async fn serve(listener: tokio::net::TcpListener) -> io::Result<()> {
    serve_with(listener, Options::default()).await
}

pub async fn serve_with(listener: tokio::net::TcpListener, options: Options) -> io::Result<()> {
    serve_with_history(listener, options, false).await
}

/// Serve with readiness requiring a successfully opened run-history store.
/// If `history_required` is false, absence of a store is reported as disabled.
pub async fn serve_with_history(
    listener: tokio::net::TcpListener,
    options: Options,
    history_required: bool,
) -> io::Result<()> {
    schedule::spawn(base_dir());
    axum::serve(listener, router_with_history(options, history_required)).await
}

/// Whether the UI was built and embedded.
pub fn has_ui() -> bool {
    Ui::get("index.html").is_some()
}

#[derive(Serialize)]
struct Health {
    name: &'static str,
    version: &'static str,
    ui: bool,
}

async fn health() -> Json<Health> {
    Json(Health {
        name: "hoppin",
        version: hoppin_core::VERSION,
        ui: has_ui(),
    })
}

/// Query of `POST /api/inspect`. Empty or `auto` values mean "detect".
#[derive(Debug, Default, Deserialize)]
pub struct InspectQuery {
    pub name: Option<String>,
    pub encoding: Option<String>,
    pub lang: Option<String>,
    pub delimiter: Option<String>,
}

/// Answer of `POST /api/inspect`.
#[derive(Debug, Serialize)]
pub struct Preview {
    #[serde(flatten)]
    pub inspection: Inspection,
    /// The delimiter itself (`delimiter` is a description).
    pub delimiter_char: String,
    pub headers: Vec<String>,
    /// First rows with the expected number of fields.
    pub sample: Vec<SampleRow>,
    /// Warnings, isolated rows and suspected mojibake as codes for the UI.
    pub issues: Vec<messages::Issue>,
}

#[derive(Debug, Serialize)]
pub struct SampleRow {
    pub line: u64,
    pub fields: Vec<String>,
}

#[derive(Serialize)]
struct ApiError {
    error: String,
    /// For the UI to show the error in its language.
    #[serde(skip_serializing_if = "Option::is_none")]
    code: Option<&'static str>,
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    params: std::collections::BTreeMap<&'static str, String>,
}

impl ApiError {
    fn new(error: String) -> ApiError {
        ApiError {
            error,
            code: None,
            params: Default::default(),
        }
    }
}

fn bad_request(msg: impl Into<String>) -> Response {
    (StatusCode::BAD_REQUEST, Json(ApiError::new(msg.into()))).into_response()
}

fn server_error(msg: impl Into<String>) -> Response {
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        Json(ApiError::new(msg.into())),
    )
        .into_response()
}

/// Builds reader options from the query.
pub fn options_from_query(q: &InspectQuery) -> Result<CsvOptions, String> {
    fn given(v: &Option<String>) -> Option<&str> {
        v.as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty() && *s != "auto")
    }
    let mut o = CsvOptions::default();
    if let Some(e) = given(&q.encoding) {
        o.encoding = Some(e.parse::<TextEncoding>().map_err(|e| e.to_string())?);
    }
    if let Some(l) = given(&q.lang) {
        // The UI sends its own language; `en` carries no hint.
        if l != "en" {
            o.lang = Some(l.parse::<LangHint>()?);
        }
    }
    if let Some(d) = given(&q.delimiter) {
        o.delimiter = Some(match d {
            "comma" | "," => b',',
            "tab" | "\\t" | "\t" => b'\t',
            "semicolon" | ";" => b';',
            "pipe" | "|" => b'|',
            _ => return Err(format!("invalid delimiter `{d}`")),
        });
    }
    Ok(o)
}

/// Keeps only the last path component, so the name cannot leave the
/// temporary directory. The name is kept because the period
/// (`売上_202611.csv` → `202611`) is read from it.
pub fn safe_file_name(name: Option<&str>) -> String {
    let base = name
        .unwrap_or_default()
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or_default()
        .trim()
        .trim_start_matches('.');
    let cleaned: String = base
        .chars()
        .filter(|c| !c.is_control() && !matches!(c, ':' | '*' | '?' | '"' | '<' | '>' | '|'))
        .collect();
    if cleaned.is_empty() {
        "upload.csv".into()
    } else {
        cleaned
    }
}

async fn inspect(Query(q): Query<InspectQuery>, body: Body) -> Response {
    let options = match options_from_query(&q) {
        Ok(o) => o,
        Err(e) => return bad_request(e),
    };
    let name = safe_file_name(q.name.as_deref());
    let dir = match tempfile::tempdir() {
        Ok(d) => d,
        Err(e) => return server_error(format!("cannot create a temporary folder: {e}")),
    };
    let path = dir.path().join(&name);
    if let Err(e) = save_body(body, &path).await {
        return bad_request(format!("upload failed: {e}"));
    }
    let result = tokio::task::spawn_blocking(move || {
        let r = preview_file(&path, options, &name);
        drop(dir);
        r
    })
    .await;
    match result {
        Ok(Ok(p)) => Json(p).into_response(),
        Ok(Err(e)) => bad_request(e.to_string()),
        Err(e) => server_error(e.to_string()),
    }
}

async fn excel_preview(Query(q): Query<excel::ExcelQuery>, body: Body) -> Response {
    let failed = |status: StatusCode, f: excel::ExcelFailure| {
        (
            status,
            Json(ApiError {
                error: f.message,
                code: Some(f.code),
                params: f.params,
            }),
        )
            .into_response()
    };
    let options = match excel::options_from_query(&q) {
        Ok(o) => o,
        Err(f) => return failed(StatusCode::BAD_REQUEST, f),
    };
    let name = safe_file_name(q.name.as_deref());
    let dir = match tempfile::tempdir() {
        Ok(d) => d,
        Err(e) => return server_error(format!("cannot create a temporary folder: {e}")),
    };
    let path = dir.path().join(&name);
    if let Err(e) = save_body(body, &path).await {
        return bad_request(format!("upload failed: {e}"));
    }
    let result = tokio::task::spawn_blocking(move || {
        let r = excel::preview_excel(&path, options, &name);
        drop(dir);
        r
    })
    .await;
    match result {
        Ok(Ok(p)) => Json(p).into_response(),
        Ok(Err(f)) => failed(StatusCode::BAD_REQUEST, f),
        Err(e) => server_error(e.to_string()),
    }
}

async fn pipeline_steps() -> Json<Vec<pipeline::StepType>> {
    Json(pipeline::step_types())
}

async fn pipeline_parse(body: String) -> Json<pipeline::Answer> {
    Json(pipeline::parse_text(&body))
}

async fn pipeline_column_lineage(
    Json(request): Json<column_lineage::Request>,
) -> Json<column_lineage::Answer> {
    Json(column_lineage::analyze(request))
}

async fn pipeline_compose(Json(p): Json<pipeline::Pipeline>) -> Json<pipeline::Answer> {
    Json(pipeline::compose(&p))
}

/// Folder that relative paths in pipelines are resolved against.
fn base_dir() -> PathBuf {
    std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}

async fn pipeline_preview(Json(req): Json<run::PreviewRequest>) -> Response {
    match tokio::task::spawn_blocking(move || {
        let secrets = secret::fill(&req.pipeline, &req.secrets);
        run::preview(&req.pipeline, &req.step, &secrets, &base_dir())
    })
    .await
    {
        Ok(a) => Json(a).into_response(),
        Err(e) => server_error(e.to_string()),
    }
}

async fn pipeline_cache(Json(req): Json<run::CacheRequest>) -> Response {
    match tokio::task::spawn_blocking(move || {
        let secrets = secret::fill(&req.pipeline, &req.secrets);
        run::cache_inputs(&req.pipeline, &req.step, &secrets, &base_dir())
    })
    .await
    {
        Ok(Ok(answer)) => Json(answer).into_response(),
        Ok(Err(error)) => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({"error": error})),
        )
            .into_response(),
        Err(error) => server_error(error.to_string()),
    }
}

async fn pipeline_preview_cached(Json(req): Json<run::ReplayRequest>) -> Response {
    match tokio::task::spawn_blocking(move || {
        let secrets = secret::fill(&req.pipeline, &req.secrets);
        run::replay_to(
            &req.pipeline,
            &req.step,
            req.target.as_deref().unwrap_or(&req.step),
            req.cache_id,
            &secrets,
            &base_dir(),
        )
    })
    .await
    {
        Ok(Ok(answer)) => Json(answer).into_response(),
        Ok(Err(error)) => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({"error": error})),
        )
            .into_response(),
        Err(error) => server_error(error.to_string()),
    }
}

async fn pipeline_cache_clear() -> Response {
    match tokio::task::spawn_blocking(run::clear_cache).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => server_error(error.to_string()),
    }
}

async fn pipeline_debug_start(Json(req): Json<run::DebugRequest>) -> Response {
    match tokio::task::spawn_blocking(move || {
        let secrets = secret::fill(&req.pipeline, &req.secrets);
        run::start_debug(
            req.pipeline,
            req.step,
            req.cache_id,
            req.condition,
            secrets,
            base_dir(),
        )
    })
    .await
    {
        Ok(Ok(started)) => Json(started).into_response(),
        Ok(Err(error)) => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({"error": error})),
        )
            .into_response(),
        Err(error) => server_error(error.to_string()),
    }
}
async fn pipeline_debug_status(axum::extract::Path(id): axum::extract::Path<u64>) -> Response {
    match run::debug_status(id) {
        Ok(status) => Json(status).into_response(),
        Err(error) => (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({"error": error})),
        )
            .into_response(),
    }
}
async fn pipeline_debug_resume(axum::extract::Path(id): axum::extract::Path<u64>) -> Response {
    match run::resume_debug(id) {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({"error": error})),
        )
            .into_response(),
    }
}
async fn pipeline_debug_cancel(axum::extract::Path(id): axum::extract::Path<u64>) -> Response {
    match run::cancel_debug(id) {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({"error": error})),
        )
            .into_response(),
    }
}

#[derive(Serialize)]
struct Started {
    id: u64,
}

async fn pipeline_run(Json(r): Json<run::RunRequest>) -> Json<Started> {
    Json(Started {
        id: run::start_profiled(r.pipeline, r.secrets, base_dir(), r.profile_steps).await,
    })
}

async fn pipeline_runs() -> Json<run::RunList> {
    Json(run::history().await)
}

#[derive(Deserialize)]
struct ExportQuery {
    /// `csv` (default) or `json`.
    #[serde(default)]
    format: Option<String>,
}

/// Every run kept, to download: CSV for a spreadsheet or JSON.
async fn pipeline_runs_export(Query(q): Query<ExportQuery>) -> Response {
    let runs = run::history_upto(1_000_000).await.runs;
    let day = chrono::Local::now().format("%Y%m%d");
    match q.format.as_deref().unwrap_or("csv") {
        "csv" => (
            [
                (header::CONTENT_TYPE, "text/csv; charset=utf-8".to_string()),
                (
                    header::CONTENT_DISPOSITION,
                    format!("attachment; filename=\"hoppin-runs-{day}.csv\""),
                ),
            ],
            run::runs_csv(&runs),
        )
            .into_response(),
        "json" => (
            [(
                header::CONTENT_DISPOSITION,
                format!("attachment; filename=\"hoppin-runs-{day}.json\""),
            )],
            Json(runs),
        )
            .into_response(),
        other => bad_request(format!("unknown format `{other}`: use csv or json")),
    }
}

async fn pipeline_of_run(axum::extract::Path(id): axum::extract::Path<u64>) -> Response {
    match run::pipeline_of(id).await {
        Some(p) => Json(p).into_response(),
        None => (
            StatusCode::NOT_FOUND,
            Json(ApiError::new(format!("no run {id}"))),
        )
            .into_response(),
    }
}

#[derive(Deserialize)]
struct Again {
    #[serde(default)]
    secrets: Vec<(String, String)>,
}

async fn pipeline_run_again(
    axum::extract::Path(id): axum::extract::Path<u64>,
    Json(a): Json<Again>,
) -> Response {
    match run::again(id, a.secrets, base_dir()).await {
        Some(id) => Json(Started { id }).into_response(),
        None => (
            StatusCode::NOT_FOUND,
            Json(ApiError::new(format!("no run {id}"))),
        )
            .into_response(),
    }
}

#[derive(Deserialize)]
struct FindQuery {
    #[serde(default)]
    q: String,
}

async fn pipeline_files(Query(f): Query<FindQuery>) -> Response {
    match tokio::task::spawn_blocking(move || files::find(&base_dir(), &f.q)).await {
        Ok(a) => Json(a).into_response(),
        Err(e) => server_error(e.to_string()),
    }
}

#[derive(Deserialize)]
struct FileQuery {
    path: String,
}

async fn pipeline_file(Query(f): Query<FileQuery>) -> Response {
    match tokio::task::spawn_blocking(move || files::open(&base_dir(), &f.path)).await {
        Ok(Ok(a)) => Json(a).into_response(),
        Ok(Err(e)) => bad_request(e),
        Err(e) => server_error(e.to_string()),
    }
}

async fn tests_list() -> Response {
    match tokio::task::spawn_blocking(move || unit_tests::list(&base_dir())).await {
        Ok(a) => Json(a).into_response(),
        Err(e) => server_error(e.to_string()),
    }
}

#[derive(Deserialize)]
struct TestRun {
    path: String,
    #[serde(default)]
    secrets: Vec<(String, String)>,
}

async fn tests_run(Json(r): Json<TestRun>) -> Response {
    match tokio::task::spawn_blocking(move || unit_tests::run(&base_dir(), &r.path, &r.secrets))
        .await
    {
        Ok(Ok(a)) => Json(a).into_response(),
        Ok(Err(e)) => bad_request(e),
        Err(e) => server_error(e.to_string()),
    }
}

async fn pipeline_run_resume(
    axum::extract::Path(id): axum::extract::Path<u64>,
    Json(a): Json<Again>,
) -> Response {
    match run::resume(id, a.secrets, base_dir()).await {
        Ok(id) => Json(Started { id }).into_response(),
        Err(e) => bad_request(e),
    }
}

#[derive(Serialize)]
struct Cancelled {
    /// False: no such run is going.
    cancelled: bool,
}

async fn pipeline_run_cancel(axum::extract::Path(id): axum::extract::Path<u64>) -> Json<Cancelled> {
    Json(Cancelled {
        cancelled: run::cancel(id),
    })
}

async fn pipeline_run_rejected(axum::extract::Path(id): axum::extract::Path<u64>) -> Response {
    let file = run::rejected_file(id).filter(|f| f.exists());
    match file.map(std::fs::read) {
        Some(Ok(bytes)) => (
            [
                (header::CONTENT_TYPE, "text/csv; charset=utf-8".to_string()),
                (
                    header::CONTENT_DISPOSITION,
                    format!("attachment; filename=\"rejected-{id}.csv\""),
                ),
            ],
            bytes,
        )
            .into_response(),
        _ => (
            StatusCode::NOT_FOUND,
            Json(ApiError::new(format!("run {id} has no rejected rows"))),
        )
            .into_response(),
    }
}

async fn connections_list() -> Response {
    match connections::list().await {
        Ok(l) => Json(l).into_response(),
        Err(e) => bad_request(e),
    }
}

async fn connections_save(Json(r): Json<connections::SaveRequest>) -> Response {
    match connections::save(r).await {
        Ok(c) => Json(c).into_response(),
        Err(e) => bad_request(e),
    }
}

async fn connection_delete(axum::extract::Path(name): axum::extract::Path<String>) -> Response {
    match connections::delete(&name).await {
        Ok(true) => Json(serde_json::json!({ "deleted": true })).into_response(),
        Ok(false) => (
            StatusCode::NOT_FOUND,
            Json(ApiError::new(format!("no saved connection {name}"))),
        )
            .into_response(),
        Err(e) => bad_request(e),
    }
}

async fn schedules_list() -> Response {
    match schedule::list().await {
        Ok(l) => Json(l).into_response(),
        Err(e) => bad_request(e),
    }
}

async fn schedules_save(Json(r): Json<schedule::ScheduleRequest>) -> Response {
    match schedule::save(r).await {
        Ok(s) => Json(s).into_response(),
        Err(e) => bad_request(e),
    }
}

#[derive(Deserialize)]
struct SchedulePreview {
    when: schedule::When,
}

async fn schedules_preview(Json(r): Json<SchedulePreview>) -> Response {
    match schedule::preview(&r.when, history::now_millis(), 5) {
        Ok(next) => Json(serde_json::json!({ "next": next })).into_response(),
        Err(p) => (
            StatusCode::BAD_REQUEST,
            Json(ApiError {
                error: p.message,
                code: Some(p.code),
                params: p.params,
            }),
        )
            .into_response(),
    }
}

async fn schedule_pipeline(axum::extract::Path(id): axum::extract::Path<u64>) -> Response {
    match schedule::pipeline(id).await {
        Ok(Some(p)) => Json(p).into_response(),
        Ok(None) => (
            StatusCode::NOT_FOUND,
            Json(ApiError::new(format!("no schedule {id}"))),
        )
            .into_response(),
        Err(e) => bad_request(e),
    }
}

async fn schedule_delete(axum::extract::Path(id): axum::extract::Path<u64>) -> Response {
    match schedule::delete(id).await {
        Ok(true) => Json(serde_json::json!({ "deleted": true })).into_response(),
        Ok(false) => (
            StatusCode::NOT_FOUND,
            Json(ApiError::new(format!("no schedule {id}"))),
        )
            .into_response(),
        Err(e) => bad_request(e),
    }
}

async fn db_test(Json(mut r): Json<db::DbRequest>) -> Json<db::DbAnswer> {
    // Passwords kept in the credential store for what was not typed.
    r = tokio::task::spawn_blocking(move || {
        let names = secret::wanted_in(&r.parameters, std::iter::once(r.url.as_str()));
        r.secrets = secret::fill_names(names, &r.secrets);
        r
    })
    .await
    .expect("the password lookup does not panic");
    Json(db::test(r).await)
}

async fn pipeline_run_status(axum::extract::Path(id): axum::extract::Path<u64>) -> Response {
    match run::status(id).await {
        Some(s) => Json(s).into_response(),
        None => (
            StatusCode::NOT_FOUND,
            Json(ApiError::new(format!("no run {id}"))),
        )
            .into_response(),
    }
}

#[derive(Deserialize)]
struct NameQuery {
    name: Option<String>,
}

async fn pipeline_import_hop(Query(q): Query<NameQuery>, body: Body) -> Response {
    let mut name = safe_file_name(q.name.as_deref());
    if ![".hpl", ".hwf"]
        .iter()
        .any(|ext| name.to_ascii_lowercase().ends_with(ext))
    {
        name.push_str(".hpl");
    }
    let dir = match tempfile::tempdir() {
        Ok(d) => d,
        Err(e) => return server_error(format!("cannot create a temporary folder: {e}")),
    };
    let path = dir.path().join(&name);
    if let Err(e) = save_body(body, &path).await {
        return bad_request(format!("upload failed: {e}"));
    }
    match tokio::task::spawn_blocking(move || {
        let a = pipeline::import_hop(&path);
        drop(dir);
        a
    })
    .await
    {
        Ok(a) => Json(a).into_response(),
        Err(e) => server_error(e.to_string()),
    }
}

#[derive(Deserialize)]
struct FilesQuery {
    #[serde(default)]
    folder: String,
    #[serde(default)]
    pattern: String,
}

#[derive(Serialize)]
struct FilesAnswer {
    files: Vec<replace::FoundFile>,
    /// Column names of the first CSV / TSV file, to pick columns from.
    headers: Vec<String>,
}

async fn replace_files(Json(q): Json<FilesQuery>) -> Response {
    let result = tokio::task::spawn_blocking(move || {
        let files = replace::find_files(&q.folder, &q.pattern)?;
        let headers = files
            .iter()
            .find(|f| {
                let n = f.name.to_ascii_lowercase();
                [".csv", ".tsv", ".txt", ".csv.gz", ".tsv.gz"]
                    .iter()
                    .any(|e| n.ends_with(e))
            })
            .and_then(|f| CsvReader::open(&f.path, CsvOptions::default()).ok())
            .map(|r| r.headers().to_vec())
            .unwrap_or_default();
        Ok::<_, String>(FilesAnswer { files, headers })
    })
    .await;
    match result {
        Ok(Ok(a)) => Json(a).into_response(),
        Ok(Err(e)) => bad_request(e),
        Err(e) => server_error(e.to_string()),
    }
}

#[derive(Serialize)]
struct PlanAnswer {
    plan: replace::PlanView,
    /// Runs the same dry run from a terminal.
    command: String,
    /// Runs the load.
    command_execute: String,
}

async fn replace_plan(
    State(o): State<Options>,
    Json(form): Json<replace::ReplaceForm>,
) -> Response {
    let Some(planner) = o.planner.clone() else {
        return (
            StatusCode::NOT_IMPLEMENTED,
            Json(ApiError::new(
                "this server cannot plan period replaces".into(),
            )),
        )
            .into_response();
    };
    let result = tokio::task::spawn_blocking(move || {
        let files = replace::find_files(&form.folder, &form.pattern)?;
        let args = replace::args(&form, &files)?;
        let plan = planner(&args)?;
        Ok::<_, String>(PlanAnswer {
            plan,
            command: replace::command_line(&args, false),
            command_execute: replace::command_line(&args, true),
        })
    })
    .await;
    match result {
        Ok(Ok(a)) => Json(a).into_response(),
        Ok(Err(e)) => bad_request(e),
        Err(e) => server_error(e.to_string()),
    }
}

/// Streams the request body to `path` (files can be larger than memory).
async fn save_body(body: Body, path: &Path) -> io::Result<()> {
    let mut file = File::create(path)?;
    let mut body = body;
    while let Some(frame) = body.frame().await {
        let frame = frame.map_err(io::Error::other)?;
        if let Some(data) = frame.data_ref() {
            file.write_all(data)?;
        }
    }
    file.flush()
}

/// Inspects a whole file and reads the first [`PREVIEW_ROWS`] rows.
/// `display_name` replaces the temporary path in the answer.
pub fn preview_file(path: &Path, options: CsvOptions, display_name: &str) -> io::Result<Preview> {
    let mut inspection = hoppin_csv::inspect(path, options.clone())?;
    inspection.file = display_name.to_string();
    let mut reader = CsvReader::open(path, options)?;
    let headers = reader.headers().to_vec();
    let delimiter_char = (reader.delimiter() as char).to_string();
    let mut sample = Vec::new();
    for row in reader.by_ref() {
        if let Row::Good(rec) = row? {
            sample.push(SampleRow {
                line: rec.line,
                fields: rec.fields,
            });
            if sample.len() >= PREVIEW_ROWS {
                break;
            }
        }
    }
    Ok(Preview {
        issues: messages::issues(&inspection),
        inspection,
        delimiter_char,
        headers,
        sample,
    })
}

const NO_UI: &str = "<!doctype html><meta charset=utf-8><title>Hoppin</title>\
<body style=\"font-family:system-ui,sans-serif;max-width:40rem;margin:4rem auto;line-height:1.6\">\
<h1>Hoppin</h1><p>The web UI was not built into this binary.</p>\
<p>Build it with <code>cd web &amp;&amp; npm ci &amp;&amp; npm run build</code>, then rebuild Hoppin. \
The API is available at <code>/api/</code>.</p></body>";

async fn static_file(uri: Uri) -> Response {
    let path = uri.path().trim_start_matches('/');
    if path.starts_with("api/") {
        return (
            StatusCode::NOT_FOUND,
            Json(ApiError::new("not found".into())),
        )
            .into_response();
    }
    let path = if path.is_empty() { "index.html" } else { path };
    // Unknown paths get index.html, so client-side routes work.
    let (file, name) = match Ui::get(path) {
        Some(f) => (f, PathBuf::from(path)),
        None => match Ui::get("index.html") {
            Some(f) => (f, PathBuf::from("index.html")),
            None => {
                return ([(header::CONTENT_TYPE, "text/html; charset=utf-8")], NO_UI)
                    .into_response();
            }
        },
    };
    let mime = file.metadata.mimetype().to_string();
    // Vite puts a content hash in asset names, so they never change.
    let cache = if name.starts_with("assets") {
        "public, max-age=31536000, immutable"
    } else {
        "no-cache"
    };
    (
        [
            (header::CONTENT_TYPE, mime),
            (header::CACHE_CONTROL, cache.into()),
        ],
        file.data.into_owned(),
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::Request;
    use tower::ServiceExt as _;

    #[test]
    fn file_names_stay_in_the_folder() {
        assert_eq!(safe_file_name(Some("../../etc/passwd")), "passwd");
        assert_eq!(
            safe_file_name(Some("C:\\data\\売上_202611.csv")),
            "売上_202611.csv"
        );
        assert_eq!(safe_file_name(Some("..")), "upload.csv");
        assert_eq!(safe_file_name(None), "upload.csv");
        assert_eq!(safe_file_name(Some("a<b>.csv")), "ab.csv");
    }

    #[test]
    fn query_options() {
        let q = InspectQuery {
            encoding: Some("cp932".into()),
            lang: Some("ja".into()),
            delimiter: Some("tab".into()),
            ..Default::default()
        };
        let o = options_from_query(&q).unwrap();
        assert_eq!(o.encoding, Some(TextEncoding::ShiftJis));
        assert_eq!(o.lang, Some(LangHint::Ja));
        assert_eq!(o.delimiter, Some(b'\t'));

        let auto = InspectQuery {
            encoding: Some("auto".into()),
            lang: Some("en".into()),
            ..Default::default()
        };
        let o = options_from_query(&auto).unwrap();
        assert_eq!(o.encoding, None);
        assert_eq!(o.lang, None);

        let bad = InspectQuery {
            encoding: Some("koi8-r".into()),
            ..Default::default()
        };
        assert!(options_from_query(&bad).is_err());
    }

    async fn call(req: Request<Body>) -> (StatusCode, serde_json::Value) {
        let res = router().oneshot(req).await.unwrap();
        let status = res.status();
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        (status, serde_json::from_slice(&bytes).unwrap_or_default())
    }

    #[tokio::test]
    async fn prometheus_metrics_endpoint_is_text_and_obeys_host_policy() {
        let response = router()
            .oneshot(
                Request::get("/metrics")
                    .header(header::HOST, "localhost:8080")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response.headers()[header::CONTENT_TYPE],
            "text/plain; version=0.0.4; charset=utf-8"
        );
        let body = response.into_body().collect().await.unwrap().to_bytes();
        assert!(
            std::str::from_utf8(&body)
                .unwrap()
                .contains("# TYPE hoppin_runs_active gauge\n")
        );
        let forbidden = router()
            .oneshot(
                Request::get("/metrics")
                    .header(header::HOST, "evil.example")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(forbidden.status(), StatusCode::FORBIDDEN);
    }

    #[tokio::test]
    async fn health_reports_version() {
        let (status, v) = call(Request::get("/api/health").body(Body::empty()).unwrap()).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(v["version"], hoppin_core::VERSION);
    }

    #[tokio::test]
    async fn inspect_shift_jis_upload() {
        // 「店舗,売上\n渋谷,1200\n新宿,980\n」 in Shift_JIS.
        let (bytes, _, _) = encoding_rs::SHIFT_JIS.encode("店舗,売上\n渋谷,1200\n新宿,980\n");
        let req = Request::post("/api/inspect?name=%E5%A3%B2%E4%B8%8A_202611.csv&lang=ja")
            .body(Body::from(bytes.into_owned()))
            .unwrap();
        let (status, v) = call(req).await;
        assert_eq!(status, StatusCode::OK, "{v}");
        assert_eq!(v["file"], "売上_202611.csv");
        assert_eq!(v["encoding"], "cp932");
        assert_eq!(v["delimiter_char"], ",");
        assert_eq!(v["period"], "202611");
        assert_eq!(v["rows"], 2);
        assert_eq!(v["headers"], serde_json::json!(["店舗", "売上"]));
        assert_eq!(
            v["sample"][0]["fields"],
            serde_json::json!(["渋谷", "1200"])
        );
        assert_eq!(v["columns"][1]["type"], "integer");
    }

    #[tokio::test]
    async fn inspect_rejects_unknown_encoding() {
        let req = Request::post("/api/inspect?name=a.csv&encoding=nope")
            .body(Body::from("a,b\n1,2\n"))
            .unwrap();
        let (status, v) = call(req).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(v["error"].as_str().unwrap().contains("unknown encoding"));
    }

    #[tokio::test]
    async fn excel_upload() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/excel/report_layout.xlsx");
        let bytes = std::fs::read(path).unwrap();
        let req = Request::post("/api/excel?name=report_layout.xlsx&range=B4:C&lang=ja")
            .body(Body::from(bytes.clone()))
            .unwrap();
        let (status, v) = call(req).await;
        assert_eq!(status, StatusCode::OK, "{v}");
        assert_eq!(v["format"], "xlsx");
        assert_eq!(v["range"], "B4:C");
        assert_eq!(v["headers"], serde_json::json!(["日付", "得意先名"]));
        assert!(v["grid"]["rows"].as_array().unwrap().len() > 3);

        let req = Request::post("/api/excel?name=report_layout.xlsx&range=Z1:A1")
            .body(Body::from(bytes))
            .unwrap();
        let (status, v) = call(req).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(v["code"], "excel_bad_range");
        assert_eq!(v["params"]["value"], "Z1:A1");
    }

    #[test]
    fn local_hosts() {
        for h in [
            "localhost",
            "localhost:4580",
            "127.0.0.1:4580",
            "192.168.1.5",
            "[::1]:4580",
        ] {
            assert!(is_local_host(h), "{h}");
        }
        for h in [
            "evil.example",
            "evil.example:4580",
            "localhost.evil.example",
            "[evil]:1",
        ] {
            assert!(!is_local_host(h), "{h}");
        }
    }

    #[tokio::test]
    async fn other_host_names_are_refused() {
        let res = router()
            .oneshot(
                Request::get("/api/health")
                    .header(header::HOST, "rebind.example:4580")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::FORBIDDEN);
        let res = router()
            .oneshot(
                Request::get("/api/health")
                    .header(header::HOST, "127.0.0.1:4580")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn replace_api_and_loopback_policy() {
        let res = router()
            .oneshot(
                Request::get("/api/health")
                    .header(header::HOST, "192.168.1.5:4580")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::FORBIDDEN);
        let res = router_with(Options {
            token: None,
            planner: None,
            any_host: true,
            verifier: None,
            ..Options::default()
        })
        .oneshot(
            Request::get("/api/health")
                .header(header::HOST, "192.168.1.5:4580")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let res = router()
            .oneshot(
                Request::post("/api/replace/plan")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from("{}"))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NOT_IMPLEMENTED);
    }

    #[tokio::test]
    async fn pipeline_api() {
        let (status, v) = call(
            Request::get("/api/pipeline/steps")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert!(v.as_array().unwrap().len() > 30);

        let src = "[[steps]]\nname = \"in\"\ntype = \"csv-input\"\nfile = \"a.csv\"\n[[steps]]\nname = \"out\"\ntype = \"csv-output\"\nfile = \"b.csv\"\n";
        let (status, v) = call(
            Request::post("/api/pipeline/parse")
                .body(Body::from(src))
                .unwrap(),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(v["problem"], serde_json::Value::Null);
        assert_eq!(v["pipeline"]["hops"][0]["from"], "in");

        let req = Request::post("/api/pipeline/compose")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(v["pipeline"].to_string()))
            .unwrap();
        let (status, c) = call(req).await;
        assert_eq!(status, StatusCode::OK, "{c}");
        assert!(c["toml"].as_str().unwrap().contains("name = \"out\""));
    }

    #[tokio::test]
    async fn hop_workflow_upload_preserves_kind_and_warns_about_children() {
        let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/hop/convert/月次処理.hwf");
        let body = std::fs::read(file).unwrap();
        let (status, result) = call(
            Request::post("/api/pipeline/import-hop?name=monthly.HWF")
                .body(Body::from(body))
                .unwrap(),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(result["problem"], serde_json::Value::Null, "{result}");
        assert_eq!(result["pipeline"]["kind"], "workflow");
        assert_eq!(
            result["pipeline"]["layout"]["売上変換"],
            serde_json::json!([500, 75])
        );
        assert!(
            result["notes"]
                .as_array()
                .unwrap()
                .iter()
                .any(|n| n.as_str().is_some_and(|s| s.contains("child pipelines")))
        );
    }

    #[tokio::test]
    async fn unknown_api_path_is_json_404() {
        let (status, _) = call(Request::get("/api/nope").body(Body::empty()).unwrap()).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn root_serves_html() {
        let res = router()
            .oneshot(Request::get("/").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let ct = res.headers()[header::CONTENT_TYPE].to_str().unwrap();
        assert!(ct.starts_with("text/html"), "{ct}");
    }
}
