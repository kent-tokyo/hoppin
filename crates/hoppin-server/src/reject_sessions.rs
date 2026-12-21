//! Interactive sessions for validating and replaying captured rejections.
use crate::{bad_request, server_error};
use axum::{
    Extension, Json,
    extract::{Path, Query},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use hoppin_engine::{definition, recovery::RejectReplaySession, runner::RunOptions};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

const MAX_SESSIONS: usize = 8;
const IDLE: Duration = Duration::from_secs(30 * 60);
const MAX_REPORTED_ERRORS: usize = 200;

#[derive(Default)]
pub(crate) struct Registry(Mutex<HashMap<String, Arc<Session>>>);
struct Session {
    replay: RejectReplaySession,
    state: Mutex<State>,
}
struct State {
    touched: Instant,
    staged: Option<Stage>,
    job: Option<Job>,
}
struct Stage {
    id: String,
    items: Vec<Correction>,
}
#[derive(Clone, Deserialize)]
pub(crate) struct Correction {
    id: u64,
    changes: Vec<(String, String)>,
}
#[derive(Clone, Serialize)]
struct ItemError {
    id: u64,
    error: String,
}
#[derive(Clone, Serialize)]
struct Job {
    running: bool,
    total: usize,
    error: Option<String>,
    processed: usize,
    succeeded: usize,
    failed: usize,
    errors: Vec<ItemError>,
}
#[derive(Deserialize)]
pub(crate) struct OpenRequest {
    run_dir: PathBuf,
    pipeline: PathBuf,
    #[serde(default)]
    params: Vec<(String, String)>,
}
#[derive(Deserialize)]
pub(crate) struct PageRequest {
    #[serde(default)]
    after: u64,
    #[serde(default = "default_limit")]
    limit: usize,
    step: Option<String>,
    column: Option<String>,
    reason: Option<String>,
    status: Option<String>,
}
fn default_limit() -> usize {
    100
}
#[derive(Deserialize)]
pub(crate) struct ValidateRequest {
    corrections: Vec<Correction>,
}
#[derive(Deserialize)]
pub(crate) struct ExecuteRequest {
    stage_id: String,
}

fn random_id() -> Result<String, String> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|e| e.to_string())?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}
fn find(registry: &Registry, id: &str) -> Option<Arc<Session>> {
    let session = registry.0.lock().ok()?.get(id)?.clone();
    session.state.lock().ok()?.touched = Instant::now();
    Some(session)
}
fn unavailable() -> Response {
    (StatusCode::NOT_FOUND, "recovery session not found").into_response()
}

pub(crate) async fn open(
    Extension(registry): Extension<Arc<Registry>>,
    Json(request): Json<OpenRequest>,
) -> Response {
    let result = tokio::task::spawn_blocking(move || {
        let definition = definition::read(&request.pipeline)?;
        let base_dir = request
            .pipeline
            .parent()
            .unwrap_or(std::path::Path::new("."))
            .to_path_buf();
        let options = RunOptions {
            base_dir,
            params: request.params,
            use_env: true,
            ..Default::default()
        };
        RejectReplaySession::open(&request.run_dir, &definition, &options)
    })
    .await;
    let replay = match result {
        Ok(Ok(replay)) => replay,
        Ok(Err(e)) => return bad_request(e),
        Err(e) => return server_error(e.to_string()),
    };
    let id = match random_id() {
        Ok(id) => id,
        Err(e) => return server_error(e),
    };
    let total = replay.len();
    let mut sessions = match registry.0.lock() {
        Ok(s) => s,
        Err(_) => return server_error("session registry unavailable"),
    };
    sessions.retain(|_, session| {
        session
            .state
            .lock()
            .map(|state| {
                state.touched.elapsed() < IDLE || state.job.as_ref().is_some_and(|job| job.running)
            })
            .unwrap_or(false)
    });
    if sessions.len() >= MAX_SESSIONS {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            "too many recovery sessions",
        )
            .into_response();
    }
    sessions.insert(
        id.clone(),
        Arc::new(Session {
            replay,
            state: Mutex::new(State {
                touched: Instant::now(),
                staged: None,
                job: None,
            }),
        }),
    );
    drop(sessions);
    let reaper_registry = registry.clone();
    let reaper_id = id.clone();
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(IDLE).await;
            let done = {
                let Ok(mut sessions) = reaper_registry.0.lock() else {
                    return;
                };
                let expired = match sessions.get(&reaper_id) {
                    None => return,
                    Some(session) => session
                        .state
                        .lock()
                        .map(|state| {
                            state.touched.elapsed() >= IDLE
                                && !state.job.as_ref().is_some_and(|job| job.running)
                        })
                        .unwrap_or(true),
                };
                if expired {
                    sessions.remove(&reaper_id);
                }
                expired
            };
            if done {
                break;
            }
        }
    });
    Json(serde_json::json!({"id": id, "total": total})).into_response()
}

pub(crate) async fn page(
    Extension(registry): Extension<Arc<Registry>>,
    Path(id): Path<String>,
    Query(query): Query<PageRequest>,
) -> Response {
    let Some(session) = find(&registry, &id) else {
        return unavailable();
    };
    if !(1..=1000).contains(&query.limit) {
        return bad_request("page size must be between 1 and 1000");
    }
    if query
        .status
        .as_deref()
        .is_some_and(|s| !matches!(s, "resolved" | "unresolved"))
    {
        return bad_request("invalid reject status");
    }
    let result = tokio::task::spawn_blocking(move || {
        let resolved = if query.status.is_some() { Some(session.replay.resolved()?) } else { None };
        let total = session.replay.len() as u64;
        let mut cursor = query.after.min(total);
        let mut items = Vec::new();
        while cursor < total && items.len() < query.limit {
            cursor += 1;
            let entry = session.replay.entry(cursor).ok_or("reject index is incomplete")?;
            if query.step.as_ref().is_some_and(|v| v != &entry.step)
                || query.column.as_ref().is_some_and(|v| entry.rejected.location.column.as_deref() != Some(v))
                || query.reason.as_ref().is_some_and(|v| !entry.rejected.reason.contains(v)) { continue; }
            let state = resolved.as_ref().map(|ids| ids.contains(&entry.id));
            if query.status.as_deref() == Some("resolved") && state != Some(true) { continue; }
            if query.status.as_deref() == Some("unresolved") && state != Some(false) { continue; }
            let fields: Vec<_> = match (&entry.schema, &entry.row) {
                (Some(schema), Some(row)) => schema.fields.iter().zip(&row.values).map(|(field, value)| serde_json::json!({"name":field.name, "type":field.ty.to_string(), "value":if value.is_null() { None } else { Some(value.to_string()) }})).collect(),
                _ => Vec::new(),
            };
            items.push(serde_json::json!({"id":entry.id,"step":entry.step,"reason":entry.rejected.reason,"fields":fields,"resolved":state}));
        }
        Ok::<_, String>(serde_json::json!({"items":items, "next_after":cursor, "total":total}))
    }).await;
    match result {
        Ok(Ok(body)) => Json(body).into_response(),
        Ok(Err(e)) => bad_request(e),
        Err(e) => server_error(e.to_string()),
    }
}

pub(crate) async fn validate(
    Extension(registry): Extension<Arc<Registry>>,
    Path(id): Path<String>,
    Json(request): Json<ValidateRequest>,
) -> Response {
    let Some(session) = find(&registry, &id) else {
        return unavailable();
    };
    if request.corrections.is_empty() {
        return bad_request("corrections are required");
    }
    let result = tokio::task::spawn_blocking(move || {
        if session
            .state
            .lock()
            .map_err(|_| "session unavailable")?
            .job
            .as_ref()
            .is_some_and(|job| job.running)
        {
            return Err("a replay is already running".to_owned());
        }
        let mut seen = std::collections::HashSet::new();
        let mut errors = Vec::new();
        let mut valid = Vec::new();
        let mut preview = Vec::new();
        for item in request.corrections {
            let result = if !seen.insert(item.id) {
                Err("duplicate reject ID".to_owned())
            } else {
                session
                    .replay
                    .correct(item.id, &item.changes, false)
            };
            match result {
                Ok((schema, row)) => {
                    if preview.len() < 100 {
                        let fields: Vec<_> = schema.fields.iter().zip(&row.values).map(|(field, value)| serde_json::json!({"name":field.name, "type":field.ty.to_string(), "value":if value.is_null() { None } else { Some(value.to_string()) }})).collect();
                        preview.push(serde_json::json!({"id":item.id,"fields":fields}));
                    }
                    valid.push(item)
                },
                Err(error) => errors.push(ItemError { id: item.id, error }),
            }
        }
        let stage_id = random_id()?;
        let mut state = session.state.lock().map_err(|_| "session unavailable")?;
        if state.job.as_ref().is_some_and(|job| job.running) {
            return Err("a replay is already running".to_owned());
        }
        let count = valid.len();
        state.staged = Some(Stage {
            id: stage_id.clone(),
            items: valid,
        });
        state.touched = Instant::now();
        Ok::<_, String>(serde_json::json!({"stage_id":stage_id,"valid":count,"errors":errors,"preview":preview,"preview_truncated":count > 100}))
    })
    .await;
    match result {
        Ok(Ok(body)) => Json(body).into_response(),
        Ok(Err(e)) => bad_request(e),
        Err(e) => server_error(e.to_string()),
    }
}

pub(crate) async fn execute(
    Extension(registry): Extension<Arc<Registry>>,
    Path(id): Path<String>,
    Json(request): Json<ExecuteRequest>,
) -> Response {
    let Some(session) = find(&registry, &id) else {
        return unavailable();
    };
    let items = {
        let mut state = match session.state.lock() {
            Ok(s) => s,
            Err(_) => return server_error("session unavailable"),
        };
        if state.job.as_ref().is_some_and(|job| job.running) {
            return bad_request("a replay is already running");
        }
        if state
            .staged
            .as_ref()
            .is_none_or(|stage| stage.id != request.stage_id)
        {
            return bad_request("validation is missing or stale");
        }
        let stage = state.staged.take().expect("checked stage");
        if stage.items.is_empty() {
            return bad_request("no validated corrections");
        }
        state.job = Some(Job {
            running: true,
            total: stage.items.len(),
            error: None,
            processed: 0,
            succeeded: 0,
            failed: 0,
            errors: Vec::new(),
        });
        stage.items
    };
    tokio::task::spawn_blocking(move || {
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            for item in items {
                let result = session.replay.correct(item.id, &item.changes, true);
                let Ok(mut state) = session.state.lock() else {
                    return;
                };
                state.touched = Instant::now();
                let Some(job) = state.job.as_mut() else {
                    return;
                };
                job.processed += 1;
                match result {
                    Ok(_) => job.succeeded += 1,
                    Err(error) => {
                        job.failed += 1;
                        if job.errors.len() < MAX_REPORTED_ERRORS {
                            job.errors.push(ItemError { id: item.id, error });
                        }
                    }
                }
            }
        }));
        if let Ok(mut state) = session.state.lock()
            && let Some(job) = state.job.as_mut()
        {
            job.running = false;
            if result.is_err() {
                job.error = Some("replay worker stopped unexpectedly".to_owned());
            }
        }
    });
    Json(serde_json::json!({"started":true})).into_response()
}

pub(crate) async fn status(
    Extension(registry): Extension<Arc<Registry>>,
    Path(id): Path<String>,
) -> Response {
    let Some(session) = find(&registry, &id) else {
        return unavailable();
    };
    let state = match session.state.lock() {
        Ok(state) => state,
        Err(_) => return server_error("session unavailable"),
    };
    Json(serde_json::json!({"job":state.job})).into_response()
}

pub(crate) async fn close(
    Extension(registry): Extension<Arc<Registry>>,
    Path(id): Path<String>,
) -> Response {
    let mut sessions = match registry.0.lock() {
        Ok(s) => s,
        Err(_) => return server_error("session registry unavailable"),
    };
    let Some(session) = sessions.get(&id) else {
        return unavailable();
    };
    let running = match session.state.lock() {
        Ok(state) => state.job.as_ref().is_some_and(|job| job.running),
        Err(_) => return server_error("session unavailable"),
    };
    if running {
        return (StatusCode::CONFLICT, "a replay is running").into_response();
    }
    sessions.remove(&id);
    StatusCode::NO_CONTENT.into_response()
}

#[cfg(test)]
mod tests {
    use axum::{
        body::Body,
        http::{Request, StatusCode},
    };
    use http_body_util::BodyExt;
    use tower::ServiceExt;

    async fn request(
        app: axum::Router,
        method: &str,
        uri: &str,
        json: Option<serde_json::Value>,
    ) -> (StatusCode, serde_json::Value) {
        let mut builder = Request::builder()
            .method(method)
            .uri(uri)
            .header("host", "localhost");
        let body = match json {
            Some(value) => {
                builder = builder.header("content-type", "application/json");
                Body::from(value.to_string())
            }
            None => Body::empty(),
        };
        let response = app.oneshot(builder.body(body).unwrap()).await.unwrap();
        let status = response.status();
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null),
        )
    }

    #[tokio::test]
    async fn preview_stage_and_replay_are_bound_to_verified_run() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_path_buf();
        let db_file = root.join("data.sqlite");
        let url = format!("sqlite://{}?mode=rwc", db_file.display());
        let mut db = hoppin_db::Db::connect(&url).await.unwrap();
        db.execute("CREATE TABLE result (id INTEGER PRIMARY KEY)")
            .await
            .unwrap();
        std::fs::write(root.join("input.csv"), "id\n1\nbad\n").unwrap();
        let pipeline = root.join("pipeline.toml");
        std::fs::write(
            &pipeline,
            format!(
                r#"
name = "replay"
[[steps]]
name = "input"
type = "csv-input"
file = "input.csv"
[[steps]]
name = "cast"
type = "cast"
columns = {{ id = "integer" }}
[[steps]]
name = "output"
type = "db-output"
url = '{url}'
table = "result"
"#
            ),
        )
        .unwrap();
        let prepared = root.join("run");
        let setup_root = root.clone();
        let setup_pipeline = pipeline.clone();
        let setup_run = prepared.clone();
        let setup_url = url.clone();
        tokio::task::spawn_blocking(move || {
            let def = hoppin_engine::definition::read(&setup_pipeline).unwrap();
            let opts = hoppin_engine::runner::RunOptions {
                base_dir: setup_root,
                ..Default::default()
            };
            hoppin_engine::recovery::prepare_captured_run(&def, &opts, &setup_run).unwrap();
            hoppin_engine::recovery::apply_captured_run(
                &setup_run,
                &std::collections::HashMap::from([("output".to_owned(), setup_url)]),
            )
            .unwrap();
        })
        .await
        .unwrap();
        let app = crate::router();
        let (status, opened) = request(
            app.clone(),
            "POST",
            "/api/recovery/sessions",
            Some(serde_json::json!({"run_dir":prepared,"pipeline":pipeline})),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{opened}");
        assert_eq!(opened["total"], 1);
        let id = opened["id"].as_str().unwrap();
        let path = format!("/api/recovery/sessions/{id}");
        let (status, rows) = request(app.clone(), "GET", &path, None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(rows["items"][0]["id"], 1);
        assert_eq!(rows["items"][0]["fields"][0]["value"], "bad");
        let (status, staged) = request(
            app.clone(),
            "POST",
            &format!("{path}/validate"),
            Some(serde_json::json!({"corrections":[{"id":1,"changes":[["id","2"]]}]})),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{staged}");
        assert_eq!(staged["valid"], 1);
        assert_eq!(staged["preview"][0]["fields"][0]["value"], "2");
        assert_eq!(
            db.query_text("SELECT COUNT(*) FROM result").await.unwrap()[0][0].as_deref(),
            Some("1")
        );
        let (status, _) = request(
            app.clone(),
            "POST",
            &format!("{path}/execute"),
            Some(serde_json::json!({"stage_id":"stale"})),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        let (status, _) = request(
            app.clone(),
            "POST",
            &format!("{path}/execute"),
            Some(serde_json::json!({"stage_id":staged["stage_id"]})),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        for _ in 0..200 {
            let (_, progress) = request(app.clone(), "GET", &format!("{path}/status"), None).await;
            if progress["job"]["running"] == false {
                assert_eq!(progress["job"]["succeeded"], 1, "{progress}");
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        assert_eq!(
            db.query_text("SELECT COUNT(*) FROM result").await.unwrap()[0][0].as_deref(),
            Some("2")
        );
        let (status, resolved) =
            request(app.clone(), "GET", &format!("{path}?status=resolved"), None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(resolved["items"].as_array().unwrap().len(), 1);
        let (status, unresolved) = request(
            app.clone(),
            "GET",
            &format!("{path}?status=unresolved"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(unresolved["items"].as_array().unwrap().len(), 0);
        let (status, _) = request(
            app.clone(),
            "POST",
            &format!("{path}/execute"),
            Some(serde_json::json!({"stage_id":staged["stage_id"]})),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        let (status, _) = request(app.clone(), "DELETE", &path, None).await;
        assert_eq!(status, StatusCode::NO_CONTENT);
        let (status, _) = request(app, "GET", &path, None).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
    }
}
