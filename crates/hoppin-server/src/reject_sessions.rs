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
#[path = "../tests/unit/reject_sessions_tests.rs"]
mod tests;
