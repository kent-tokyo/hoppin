//! The user and role API with no users kept, and refusals with them. One
//! test each, since the folder is the process's working directory.

use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use hoppin_server::users::{Users, default_path};
use hoppin_server::{Options, router_with};
use serde_json::{Value, json};
use tower::ServiceExt as _;

async fn send(
    app: &Router,
    method: &str,
    uri: &str,
    cookie: &str,
    body: Value,
) -> (StatusCode, String) {
    let mut request = Request::builder()
        .method(method)
        .uri(uri)
        .header(header::HOST, "localhost:4580")
        .header(header::COOKIE, cookie);
    let body = if body.is_null() {
        Body::empty()
    } else {
        request = request.header(header::CONTENT_TYPE, "application/json");
        Body::from(body.to_string())
    };
    let response = app
        .clone()
        .oneshot(request.body(body).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let set = response
        .headers()
        .get(header::SET_COOKIE)
        .and_then(|c| c.to_str().ok())
        .map(|c| c.split(';').next().unwrap().to_string());
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    (
        status,
        set.unwrap_or_else(|| String::from_utf8_lossy(&bytes).into_owned()),
    )
}

#[tokio::test]
async fn without_users_the_api_says_so() {
    let app = router_with(Options::default());
    let body = json!({"name": "a", "password": "b", "old": "a"});
    for (method, uri) in [
        ("POST", "/api/sign-in"),
        ("GET", "/api/users"),
        ("POST", "/api/users"),
        ("DELETE", "/api/users/a"),
        ("POST", "/api/users/a/password"),
        ("DELETE", "/api/roles/a"),
    ] {
        let (status, text) = send(&app, method, uri, "", body.clone()).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{method} {uri}: {text}");
        assert!(text.contains("no_users"), "{text}");
    }
    let change = json!({"old": "a", "new": "b"});
    let (status, text) = send(&app, "POST", "/api/password", "", change).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{text}");
    let role = json!({"name": "r", "grants": [], "parameters": []});
    let (status, _) = send(&app, "POST", "/api/roles", "", role).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, text) = send(&app, "POST", "/api/sign-out", "", Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{text}");
}

#[tokio::test]
async fn wrong_requests_with_users() {
    let dir = tempfile::tempdir().unwrap();
    let users = Users::open(&default_path(dir.path())).await.unwrap();
    users
        .add("boss", true, &[], "first password")
        .await
        .unwrap();
    let app = router_with(Options {
        users: Some(Arc::new(users)),
        ..Options::default()
    });
    let sign = json!({"name": "boss", "password": "first password"});
    let (status, cookie) = send(&app, "POST", "/api/sign-in", "", sign).await;
    assert_eq!(status, StatusCode::OK);
    let change = json!({"old": "first password", "new": "second password"});
    let (status, cookie) = send(&app, "POST", "/api/password", &cookie, change).await;
    assert_eq!(status, StatusCode::OK);
    let wrong = json!({"old": "nope nope nope", "new": "third password"});
    let (status, _) = send(&app, "POST", "/api/password", &cookie, wrong).await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    for (method, uri, body) in [
        ("POST", "/api/users", json!({"name": "boss", "new": true})),
        ("POST", "/api/users", json!({"name": "ghost", "roles": []})),
        (
            "POST",
            "/api/users",
            json!({"name": "t", "roles": ["no"], "new": true}),
        ),
        ("DELETE", "/api/users/ghost", Value::Null),
        ("POST", "/api/users/ghost/password", Value::Null),
        ("DELETE", "/api/roles/ghost", Value::Null),
        (
            "POST",
            "/api/roles",
            json!({"name": "", "grants": [], "parameters": []}),
        ),
    ] {
        let (status, text) = send(&app, method, uri, &cookie, body.clone()).await;
        assert_eq!(
            status,
            StatusCode::BAD_REQUEST,
            "{method} {uri} {body}: {text}"
        );
    }
    let new = json!({"name": "sato", "new": true});
    let (status, text) = send(&app, "POST", "/api/users", &cookie, new).await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let (status, _) = send(
        &app,
        "POST",
        "/api/users/sato/password",
        &cookie,
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let change = json!({"name": "sato", "admin": true});
    let (status, _) = send(&app, "POST", "/api/users", &cookie, change).await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = send(&app, "DELETE", "/api/users/sato", &cookie, Value::Null).await;
    assert_eq!(status, StatusCode::OK);
    let (status, text) = send(&app, "GET", "/api/users", &cookie, Value::Null).await;
    assert_eq!(status, StatusCode::OK);
    assert!(text.contains("boss"), "{text}");

    // Many wrong passwords make the next one wait.
    let bad = json!({"name": "boss", "password": "wrong password"});
    let mut last = StatusCode::OK;
    for _ in 0..30 {
        last = send(&app, "POST", "/api/sign-in", "", bad.clone()).await.0;
        if last == StatusCode::TOO_MANY_REQUESTS {
            break;
        }
    }
    assert_eq!(last, StatusCode::TOO_MANY_REQUESTS);
    let (status, _) = send(&app, "POST", "/api/sign-out", &cookie, Value::Null).await;
    assert_eq!(status, StatusCode::OK);
}
