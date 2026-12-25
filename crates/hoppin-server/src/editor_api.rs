//! Requests of the pipeline editor: parsing, previews, debugging and Hop import.

use super::*;

pub(super) async fn pipeline_steps() -> Json<Vec<pipeline::StepType>> {
    Json(pipeline::step_types())
}

pub(super) async fn pipeline_parse(body: String) -> Json<pipeline::Answer> {
    Json(pipeline::parse_text(&body))
}

pub(super) async fn pipeline_column_lineage(
    Json(request): Json<column_lineage::Request>,
) -> Json<column_lineage::Answer> {
    Json(column_lineage::analyze(request))
}

pub(super) async fn pipeline_compose(Json(p): Json<pipeline::Pipeline>) -> Json<pipeline::Answer> {
    Json(pipeline::compose(&p))
}

/// Likely mistakes in how the pipeline or workflow is put together.
pub(super) async fn pipeline_design(Json(p): Json<pipeline::Pipeline>) -> Response {
    match tokio::task::spawn_blocking(move || design::check(&p, &base_dir())).await {
        Ok(found) => Json(found).into_response(),
        Err(e) => server_error(e.to_string()),
    }
}

/// Folder that relative paths in pipelines are resolved against.
pub(super) fn base_dir() -> PathBuf {
    std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}

pub(super) async fn pipeline_preview(Json(req): Json<run::PreviewRequest>) -> Response {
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

pub(super) async fn pipeline_cache(Json(req): Json<run::CacheRequest>) -> Response {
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

pub(super) async fn pipeline_preview_cached(Json(req): Json<run::ReplayRequest>) -> Response {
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

pub(super) async fn pipeline_cache_clear() -> Response {
    match tokio::task::spawn_blocking(run::clear_cache).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => server_error(error.to_string()),
    }
}

pub(super) async fn pipeline_debug_start(Json(req): Json<run::DebugRequest>) -> Response {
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

pub(super) async fn pipeline_debug_status(
    axum::extract::Path(id): axum::extract::Path<u64>,
) -> Response {
    match run::debug_status(id) {
        Ok(status) => Json(status).into_response(),
        Err(error) => (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({"error": error})),
        )
            .into_response(),
    }
}

pub(super) async fn pipeline_debug_resume(
    axum::extract::Path(id): axum::extract::Path<u64>,
) -> Response {
    match run::resume_debug(id) {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({"error": error})),
        )
            .into_response(),
    }
}

pub(super) async fn pipeline_debug_cancel(
    axum::extract::Path(id): axum::extract::Path<u64>,
) -> Response {
    match run::cancel_debug(id) {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({"error": error})),
        )
            .into_response(),
    }
}

#[derive(Deserialize)]
pub(super) struct NameQuery {
    pub(super) name: Option<String>,
}

pub(super) async fn pipeline_import_hop(Query(q): Query<NameQuery>, body: Body) -> Response {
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
