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
