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
#[path = "../tests/unit/http_logging_tests.rs"]
mod tests;
