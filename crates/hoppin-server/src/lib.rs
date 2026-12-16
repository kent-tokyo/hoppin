//! Local web UI and HTTP API (Axum).
//!
//! The UI is built from `web/` into `ui-dist/` and embedded in the binary,
//! so `hoppin serve` needs nothing else on disk. Without a built UI the
//! server still answers the API and shows a short page saying how to
//! build it.
//!
//! The API is a thin layer over the other crates:
//!
//! - `GET  /api/health`: version
//! - `POST /api/inspect?name=<file name>[&encoding=..][&lang=..][&delimiter=..]`
//!   with the file as the request body: what `hoppin inspect` reports,
//!   plus the column names and the first rows for a preview
//! - `POST /api/replace/files` `{folder, pattern}`: monthly files in a folder,
//!   with the months in their names and the first file's columns
//! - `POST /api/replace/plan` [`replace::ReplaceForm`]: the period replace
//!   dry run and the command that runs it
//!
//! When the server listens on this computer only, requests must name
//! `localhost` (or a loopback address) as their host, so a web page on
//! another site cannot reach the API through DNS rebinding.

pub mod messages;
pub mod replace;

use std::fs::File;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};

use axum::Router;
use axum::body::Body;
use axum::extract::{Query, Request, State};
use axum::http::{StatusCode, Uri, header};
use axum::middleware::{self, Next};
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

/// Server settings.
#[derive(Clone, Default)]
pub struct Options {
    /// Builds period replace plans (from the `hoppin` command line package).
    pub planner: Option<replace::Planner>,
    /// Accept requests for any host name (the server listens on a network
    /// address). Otherwise only `localhost` and loopback addresses.
    pub any_host: bool,
}

/// The router with the API and the embedded UI, without a replace planner.
pub fn router() -> Router {
    router_with(Options::default())
}

pub fn router_with(options: Options) -> Router {
    let any_host = options.any_host;
    Router::new()
        .route("/api/health", get(health))
        .route("/api/inspect", post(inspect))
        .route("/api/replace/files", post(replace_files))
        .route("/api/replace/plan", post(replace_plan))
        .fallback(static_file)
        .with_state(options)
        .layer(middleware::from_fn_with_state(any_host, check_host))
}

/// Serves until the process ends.
pub async fn serve(listener: tokio::net::TcpListener) -> io::Result<()> {
    serve_with(listener, Options::default()).await
}

pub async fn serve_with(listener: tokio::net::TcpListener, options: Options) -> io::Result<()> {
    axum::serve(listener, router_with(options)).await
}

/// Whether `host` (a Host header, with or without port) names this computer.
pub fn is_local_host(host: &str) -> bool {
    if let Ok(ip) = host.parse::<std::net::IpAddr>() {
        return ip.is_loopback();
    }
    let name = if let Some(rest) = host.strip_prefix('[') {
        rest.split(']').next().unwrap_or_default()
    } else {
        host.rsplit_once(':').map_or(host, |(h, _)| h)
    };
    name.eq_ignore_ascii_case("localhost")
        || name
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback())
}

async fn check_host(State(any_host): State<bool>, req: Request, next: Next) -> Response {
    if !any_host {
        let host = req
            .headers()
            .get(header::HOST)
            .and_then(|h| h.to_str().ok())
            .unwrap_or_default();
        if !is_local_host(host) {
            return (StatusCode::FORBIDDEN, "Hoppin answers to localhost only").into_response();
        }
    }
    next.run(req).await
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
}

fn bad_request(msg: impl Into<String>) -> Response {
    (
        StatusCode::BAD_REQUEST,
        Json(ApiError { error: msg.into() }),
    )
        .into_response()
}

fn server_error(msg: impl Into<String>) -> Response {
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        Json(ApiError { error: msg.into() }),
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
            Json(ApiError {
                error: "this server cannot plan period replaces".into(),
            }),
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
            Json(ApiError {
                error: "not found".into(),
            }),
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

    #[test]
    fn local_hosts() {
        for h in [
            "localhost",
            "localhost:4580",
            "LOCALHOST:1",
            "127.0.0.1:4580",
            "[::1]:4580",
            "::1",
        ] {
            assert!(is_local_host(h), "{h}");
        }
        for h in [
            "",
            "evil.example:4580",
            "192.168.1.5:4580",
            "localhost.evil.example",
        ] {
            assert!(!is_local_host(h), "{h}");
        }
    }

    #[tokio::test]
    async fn other_hosts_are_refused() {
        let req = Request::get("/api/health")
            .header(header::HOST, "evil.example:4580")
            .body(Body::empty())
            .unwrap();
        let res = router().oneshot(req).await.unwrap();
        assert_eq!(res.status(), StatusCode::FORBIDDEN);
        let open = router_with(Options {
            any_host: true,
            ..Options::default()
        });
        let req = Request::get("/api/health")
            .header(header::HOST, "192.168.1.5:4580")
            .body(Body::empty())
            .unwrap();
        assert_eq!(open.oneshot(req).await.unwrap().status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn plan_needs_a_planner() {
        let req = Request::post("/api/replace/plan")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from("{}"))
            .unwrap();
        let (status, _) = call(req).await;
        assert_eq!(status, StatusCode::NOT_IMPLEMENTED);
    }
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
            encoding: Some("latin-9".into()),
            ..Default::default()
        };
        assert!(options_from_query(&bad).is_err());
    }

    async fn call(mut req: Request<Body>) -> (StatusCode, serde_json::Value) {
        req.headers_mut()
            .insert(header::HOST, "localhost:4580".parse().unwrap());
        let res = router().oneshot(req).await.unwrap();
        let status = res.status();
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        (status, serde_json::from_slice(&bytes).unwrap_or_default())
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
    async fn unknown_api_path_is_json_404() {
        let (status, _) = call(Request::get("/api/nope").body(Body::empty()).unwrap()).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn root_serves_html() {
        let res = router()
            .oneshot(
                Request::get("/")
                    .header(header::HOST, "127.0.0.1:4580")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let ct = res.headers()[header::CONTENT_TYPE].to_str().unwrap();
        assert!(ct.starts_with("text/html"), "{ct}");
    }
}
