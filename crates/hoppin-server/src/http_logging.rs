//! Optional, bounded HTTP request logs. Never record request data or raw paths.

use std::io::Write as _;
use std::sync::Arc;
use std::time::Instant;

use axum::extract::{MatchedPath, Request, State};
use axum::middleware::Next;
use axum::response::Response;
use chrono::SecondsFormat;
use serde::Serialize;

const QUEUE_CAPACITY: usize = 1024;
type Sink = Arc<dyn Fn(String) + Send + Sync>;

#[derive(Clone, Default)]
pub(crate) struct Config {
    sink: Option<Sink>,
}

/// `json` explicitly enables this process-local best-effort logger.
pub(crate) fn config() -> Config {
    if std::env::var_os("HOPPIN_HTTP_LOG").as_deref() != Some(std::ffi::OsStr::new("json")) {
        return Config::default();
    }
    let (send, receive) = std::sync::mpsc::sync_channel::<String>(QUEUE_CAPACITY);
    let started = std::thread::Builder::new()
        .name("hoppin-http-log".into())
        .spawn(move || {
            let stderr = std::io::stderr();
            for line in receive {
                let mut stderr = stderr.lock();
                let _ = stderr.write_all(line.as_bytes());
                let _ = stderr.write_all(b"\n");
            }
        });
    if started.is_err() {
        eprintln!("hoppin: could not start HTTP log worker");
        return Config::default();
    }
    Config {
        sink: Some(queue_sink(send)),
    }
}

fn queue_sink(send: std::sync::mpsc::SyncSender<String>) -> Sink {
    Arc::new(move |line| {
        let _ = send.try_send(line);
    })
}

#[derive(Serialize)]
struct Event<'a> {
    event: &'static str,
    timestamp: String,
    method: &'static str,
    route: &'a str,
    status: u16,
    duration_ms: u64,
}

fn method_name(method: &axum::http::Method) -> &'static str {
    match method.as_str() {
        "GET" => "GET",
        "POST" => "POST",
        "PUT" => "PUT",
        "PATCH" => "PATCH",
        "DELETE" => "DELETE",
        "HEAD" => "HEAD",
        "OPTIONS" => "OPTIONS",
        _ => "OTHER",
    }
}

pub(crate) async fn middleware(
    State(config): State<Config>,
    request: Request,
    next: Next,
) -> Response {
    let Some(sink) = config.sink else {
        return next.run(request).await;
    };
    let method = method_name(request.method());
    // MatchedPath is a route template chosen by Axum, never the user-supplied
    // URL. Unknown/fallback routes do not expose their path or query string.
    let route = request
        .extensions()
        .get::<MatchedPath>()
        .map(|p| p.as_str().to_owned());
    let start = Instant::now();
    let response = next.run(request).await;
    let event = Event {
        event: "http_request",
        timestamp: chrono::Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true),
        method,
        route: route.as_deref().unwrap_or("unmatched"),
        status: response.status().as_u16(),
        duration_ms: start.elapsed().as_millis().min(u128::from(u64::MAX)) as u64,
    };
    if let Ok(line) = serde_json::to_string(&event) {
        sink(line);
    }
    response
}

#[cfg(test)]
mod tests {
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
}
