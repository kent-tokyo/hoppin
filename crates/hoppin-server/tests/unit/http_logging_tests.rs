use super::*;
use axum::{
    Router,
    body::Body,
    http::{Method, Request, StatusCode},
    routing::get,
};
use std::sync::Mutex;
use tower::ServiceExt as _;

#[tokio::test]
async fn logs_templates_and_never_user_supplied_request_data() {
    let lines = Arc::new(Mutex::new(Vec::<String>::new()));
    let captured = lines.clone();
    let config = Config {
        sink: Some(Arc::new(move |line| captured.lock().unwrap().push(line))),
    };
    let app = Router::new()
        .route(
            "/items/{id}",
            get(|| async { "ok" }).post(|| async { "ok" }),
        )
        .layer(axum::middleware::from_fn_with_state(config, middleware));
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/items/private-id?token=secret-value")
                .header("authorization", "Bearer private-header")
                .body(Body::from("private-body"))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let response = app
        .oneshot(
            Request::builder()
                .method(Method::from_bytes(b"PRIVATE-METHOD").unwrap())
                .uri("/unmatched-private?token=secret-value")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    let rows = lines.lock().unwrap();
    assert_eq!(rows.len(), 2);
    let first: serde_json::Value = serde_json::from_str(&rows[0]).unwrap();
    assert_eq!(first["event"], "http_request");
    assert_eq!(first["route"], "/items/{id}");
    assert_eq!(first["method"], "POST");
    assert_eq!(first["status"], 200);
    assert!(first["duration_ms"].is_u64());
    let second: serde_json::Value = serde_json::from_str(&rows[1]).unwrap();
    assert_eq!(second["route"], "unmatched");
    assert_eq!(second["method"], "OTHER");
    assert_eq!(second["status"], 404);
    for row in rows.iter() {
        for secret in [
            "private-id",
            "secret-value",
            "private-header",
            "private-body",
            "unmatched-private",
            "PRIVATE-METHOD",
        ] {
            assert!(!row.contains(secret));
        }
    }
}

#[tokio::test]
async fn actual_api_router_keeps_identifiers_and_queries_out_of_logs() {
    let lines = Arc::new(Mutex::new(Vec::<String>::new()));
    let captured = lines.clone();
    let config = Config {
        sink: Some(Arc::new(move |line| captured.lock().unwrap().push(line))),
    };
    let app = crate::router().layer(axum::middleware::from_fn_with_state(config, middleware));
    let response = app
        .oneshot(
            Request::builder()
                .uri("/api/pipeline/run/987654?token=private-token")
                .header("host", "localhost:4580")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    let rows = lines.lock().unwrap();
    assert_eq!(rows.len(), 1);
    let event: serde_json::Value = serde_json::from_str(&rows[0]).unwrap();
    assert_eq!(event["route"], "/api/pipeline/run/{id}");
    assert!(!rows[0].contains("987654"));
    assert!(!rows[0].contains("private-token"));
}

#[test]
fn full_queue_drops_new_events_without_waiting() {
    let (send, receive) = std::sync::mpsc::sync_channel(1);
    let sink = queue_sink(send);
    sink("first".into());
    sink("second".into());
    assert_eq!(receive.try_recv().unwrap(), "first");
    assert!(receive.try_recv().is_err());
}

#[tokio::test]
async fn disabled_logging_does_not_change_responses() {
    let app = Router::new().route("/", get(|| async { "ok" })).layer(
        axum::middleware::from_fn_with_state(Config::default(), middleware),
    );
    let response = app
        .oneshot(Request::builder().uri("/").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
}
