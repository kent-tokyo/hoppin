//! Who may use the API.

use axum::body::Body;
use axum::http::{Request, Response, StatusCode, header};
use hoppin_server::{Options, router_with};
use tower::ServiceExt as _;

const TOKEN: &str = "0123456789abcdef0123";

async fn send(token: bool, method: &str, uri: &str, headers: &[(&str, &str)]) -> Response<Body> {
    let mut request = Request::builder()
        .method(method)
        .uri(uri)
        .header(header::HOST, "192.168.1.5:4580");
    for (k, v) in headers {
        request = request.header(*k, *v);
    }
    router_with(Options {
        any_host: true,
        token: token.then(|| TOKEN.to_string()),
        ..Options::default()
    })
    .oneshot(request.body(Body::empty()).unwrap())
    .await
    .unwrap()
}

#[tokio::test]
async fn the_api_needs_the_token() {
    let steps = "/api/pipeline/steps";
    for (uri, headers, expected) in [
        (steps, vec![], StatusCode::UNAUTHORIZED),
        ("/metrics", vec![], StatusCode::UNAUTHORIZED),
        ("/api/health", vec![], StatusCode::OK),
        (
            steps,
            vec![("authorization", "Bearer 0123456789abcdef0123")],
            StatusCode::OK,
        ),
        (
            steps,
            vec![("cookie", "a=1; hoppin_token_4580=0123456789abcdef0123")],
            StatusCode::OK,
        ),
        (
            steps,
            vec![("cookie", "hoppin_token_4580=wrong")],
            StatusCode::UNAUTHORIZED,
        ),
    ] {
        let status = send(true, "GET", uri, &headers).await.status();
        assert_eq!(status, expected, "{uri} {headers:?}");
    }
}

#[tokio::test]
async fn opening_the_printed_address_sets_the_cookie() {
    let response = send(true, "GET", &format!("/?token={TOKEN}&x=1"), &[]).await;
    assert_eq!(response.status(), StatusCode::SEE_OTHER);
    assert_eq!(response.headers()[header::LOCATION], "/?x=1");
    let cookie = response.headers()[header::SET_COOKIE].to_str().unwrap();
    assert!(cookie.starts_with("hoppin_token_4580="), "{cookie}");
    assert!(cookie.contains("HttpOnly") && cookie.contains("SameSite=Strict"));
    let wrong = send(true, "GET", "/?token=nope", &[]).await;
    assert!(!wrong.headers().contains_key(header::SET_COOKIE));
}

#[tokio::test]
async fn other_sites_cannot_change_anything() {
    let uri = "/api/pipeline/run/1/cancel";
    for (headers, refused) in [
        (vec![], false),
        (vec![("origin", "http://192.168.1.5:4580")], false),
        (vec![("sec-fetch-site", "same-origin")], false),
        (vec![("origin", "http://evil.test")], true),
        (vec![("origin", "null")], true),
        (vec![("sec-fetch-site", "cross-site")], true),
        (vec![("sec-fetch-site", "same-site")], true),
    ] {
        let status = send(false, "POST", uri, &headers).await.status();
        assert_eq!(status == StatusCode::FORBIDDEN, refused, "{headers:?}");
    }
}

#[tokio::test]
async fn the_ui_cannot_be_framed() {
    let response = send(false, "GET", "/", &[]).await;
    assert_eq!(response.headers()["x-frame-options"], "DENY");
    assert_eq!(
        response.headers()["content-security-policy"],
        "frame-ancestors 'none'"
    );
}
