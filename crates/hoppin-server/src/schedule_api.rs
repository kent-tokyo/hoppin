//! Requests about schedules.

use super::*;

pub(super) async fn schedules_list() -> Response {
    match schedule::list().await {
        Ok(l) => Json(l).into_response(),
        Err(e) => bad_request(e),
    }
}

pub(super) async fn schedules_save(Json(r): Json<schedule::ScheduleRequest>) -> Response {
    match schedule::save(r).await {
        Ok(s) => Json(s).into_response(),
        Err(e) => bad_request(e),
    }
}

#[derive(Deserialize)]
pub(super) struct SchedulePreview {
    pub(super) when: schedule::When,
}

pub(super) async fn schedules_preview(Json(r): Json<SchedulePreview>) -> Response {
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

pub(super) async fn schedule_pipeline(
    axum::extract::Path(id): axum::extract::Path<u64>,
) -> Response {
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

pub(super) async fn schedule_delete(axum::extract::Path(id): axum::extract::Path<u64>) -> Response {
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
