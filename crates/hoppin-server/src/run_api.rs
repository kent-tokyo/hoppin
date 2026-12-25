//! Requests about runs.

use super::*;

#[derive(Serialize)]
pub(super) struct Started {
    pub(super) id: u64,
}

pub(super) async fn pipeline_run(Json(r): Json<run::RunRequest>) -> Json<Started> {
    Json(Started {
        id: run::start_profiled(r.pipeline, r.secrets, base_dir(), r.profile_steps).await,
    })
}

pub(super) async fn pipeline_runs() -> Json<run::RunList> {
    Json(run::history().await)
}

#[derive(Deserialize)]
pub(super) struct ExportQuery {
    /// `csv` (default) or `json`.
    #[serde(default)]
    pub(super) format: Option<String>,
}

/// Every run kept, to download: CSV for a spreadsheet or JSON.
pub(super) async fn pipeline_runs_export(Query(q): Query<ExportQuery>) -> Response {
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

pub(super) async fn pipeline_of_run(axum::extract::Path(id): axum::extract::Path<u64>) -> Response {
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
pub(super) struct Again {
    #[serde(default)]
    pub(super) secrets: Vec<(String, String)>,
}

pub(super) async fn pipeline_run_again(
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

pub(super) async fn pipeline_run_resume(
    axum::extract::Path(id): axum::extract::Path<u64>,
    Json(a): Json<Again>,
) -> Response {
    match run::resume(id, a.secrets, base_dir()).await {
        Ok(id) => Json(Started { id }).into_response(),
        Err(e) => bad_request(e),
    }
}

#[derive(Serialize)]
pub(super) struct Cancelled {
    /// False: no such run is going.
    pub(super) cancelled: bool,
}

pub(super) async fn pipeline_run_cancel(
    axum::extract::Path(id): axum::extract::Path<u64>,
) -> Json<Cancelled> {
    Json(Cancelled {
        cancelled: run::cancel(id),
    })
}

pub(super) async fn pipeline_run_rejected(
    axum::extract::Path(id): axum::extract::Path<u64>,
) -> Response {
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

pub(super) async fn pipeline_run_status(
    axum::extract::Path(id): axum::extract::Path<u64>,
) -> Response {
    match run::status(id).await {
        Some(s) => Json(s).into_response(),
        None => (
            StatusCode::NOT_FOUND,
            Json(ApiError::new(format!("no run {id}"))),
        )
            .into_response(),
    }
}
