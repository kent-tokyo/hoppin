use super::*;
use axum::body::Body;
use axum::http::Request;
use http_body_util::BodyExt as _;
use tower::ServiceExt as _;

#[tokio::test]
async fn reflects_disabled_missing_and_readable_history() {
    assert_eq!(
        evaluate(false, None, STORE_TIMEOUT).await,
        Ready {
            ready: true,
            history: "disabled"
        }
    );
    assert_eq!(
        evaluate(true, None, STORE_TIMEOUT).await,
        Ready {
            ready: false,
            history: "unavailable"
        }
    );
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("history.sqlite"), 30)
        .await
        .unwrap();
    assert_eq!(
        evaluate(true, Some(&store), STORE_TIMEOUT).await,
        Ready {
            ready: true,
            history: "ok"
        }
    );
    sqlx::query("DROP TABLE schedules")
        .execute(&store.pool)
        .await
        .unwrap();
    assert_eq!(
        evaluate(true, Some(&store), STORE_TIMEOUT).await,
        Ready {
            ready: false,
            history: "unavailable"
        }
    );
    store.pool.close().await;
    assert_eq!(
        evaluate(true, Some(&store), STORE_TIMEOUT).await,
        Ready {
            ready: false,
            history: "unavailable"
        }
    );
}

#[tokio::test]
async fn times_out_when_history_connection_is_busy() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("history.sqlite"), 30)
        .await
        .unwrap();
    let connection = store.pool.acquire().await.unwrap();
    assert_eq!(
        evaluate(true, Some(&store), Duration::from_millis(20)).await,
        Ready {
            ready: false,
            history: "timeout"
        }
    );
    drop(connection);
    assert_eq!(
        evaluate(true, Some(&store), STORE_TIMEOUT).await,
        Ready {
            ready: true,
            history: "ok"
        }
    );
}
#[tokio::test]
async fn readiness_http_reports_configuration_and_obeys_host_policy() {
    let req = || {
        Request::get("/api/ready")
            .header(header::HOST, "localhost:4580")
            .body(Body::empty())
            .unwrap()
    };
    let response = crate::router_with_history(crate::Options::default(), false)
        .oneshot(req())
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    let body = response.into_body().collect().await.unwrap().to_bytes();
    let value: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(
        value,
        serde_json::json!({"ready":true, "history":"disabled"})
    );
    let response = crate::router_with_history(crate::Options::default(), true)
        .oneshot(req())
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    let body = response.into_body().collect().await.unwrap().to_bytes();
    let value: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(
        value,
        serde_json::json!({"ready":false, "history":"unavailable"})
    );
    let forbidden = crate::router()
        .oneshot(
            Request::get("/api/ready")
                .header(header::HOST, "untrusted.example")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(forbidden.status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn readiness_is_served_over_http() {
    use std::io::{Read, Write};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        axum::serve(
            listener,
            crate::router_with_history(crate::Options::default(), true),
        )
        .await
        .unwrap();
    });
    let response = tokio::task::spawn_blocking(move || {
        let mut stream = std::net::TcpStream::connect(address).unwrap();
        stream
            .set_read_timeout(Some(std::time::Duration::from_secs(5)))
            .unwrap();
        stream
            .write_all(b"GET /api/ready HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
            .unwrap();
        let mut response = String::new();
        stream.read_to_string(&mut response).unwrap();
        response
    })
    .await
    .unwrap();
    server.abort();
    assert!(response.starts_with("HTTP/1.1 503"), "{response}");
    assert!(
        response.contains("\"history\":\"unavailable\""),
        "{response}"
    );
}
