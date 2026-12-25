//! Requests about pipeline files, tests and database connections.

use super::*;

#[derive(Deserialize)]
pub(super) struct FindQuery {
    #[serde(default)]
    pub(super) q: String,
}

pub(super) async fn pipeline_files(Query(f): Query<FindQuery>) -> Response {
    match tokio::task::spawn_blocking(move || files::find(&base_dir(), &f.q)).await {
        Ok(a) => Json(a).into_response(),
        Err(e) => server_error(e.to_string()),
    }
}

#[derive(Deserialize)]
pub(super) struct FileQuery {
    pub(super) path: String,
}

pub(super) async fn pipeline_file(Query(f): Query<FileQuery>) -> Response {
    match tokio::task::spawn_blocking(move || files::open(&base_dir(), &f.path)).await {
        Ok(Ok(a)) => Json(a).into_response(),
        Ok(Err(e)) => bad_request(e),
        Err(e) => server_error(e.to_string()),
    }
}

pub(super) async fn tests_list() -> Response {
    match tokio::task::spawn_blocking(move || unit_tests::list(&base_dir())).await {
        Ok(a) => Json(a).into_response(),
        Err(e) => server_error(e.to_string()),
    }
}

#[derive(Deserialize)]
pub(super) struct TestRun {
    pub(super) path: String,
    #[serde(default)]
    pub(super) secrets: Vec<(String, String)>,
}

pub(super) async fn tests_run(Json(r): Json<TestRun>) -> Response {
    match tokio::task::spawn_blocking(move || unit_tests::run(&base_dir(), &r.path, &r.secrets))
        .await
    {
        Ok(Ok(a)) => Json(a).into_response(),
        Ok(Err(e)) => bad_request(e),
        Err(e) => server_error(e.to_string()),
    }
}

pub(super) async fn connections_list() -> Response {
    match connections::list().await {
        Ok(l) => Json(l).into_response(),
        Err(e) => bad_request(e),
    }
}

pub(super) async fn connections_save(Json(r): Json<connections::SaveRequest>) -> Response {
    match connections::save(r).await {
        Ok(c) => Json(c).into_response(),
        Err(e) => bad_request(e),
    }
}

pub(super) async fn connection_delete(
    axum::extract::Path(name): axum::extract::Path<String>,
) -> Response {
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

pub(super) async fn db_test(Json(mut r): Json<db::DbRequest>) -> Json<db::DbAnswer> {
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

#[derive(Deserialize)]
pub(super) struct BrowseQuery {
    #[serde(default)]
    dir: String,
}

pub(super) async fn browse_folder(Query(q): Query<BrowseQuery>) -> Response {
    match tokio::task::spawn_blocking(move || browse::list(&base_dir(), &q.dir)).await {
        Ok(Ok(a)) => Json(a).into_response(),
        Ok(Err(e)) => bad_request(e),
        Err(e) => server_error(e.to_string()),
    }
}
