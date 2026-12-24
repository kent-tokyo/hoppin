//! Who may use the web API.
//!
//! On this computer only (the default) no sign-in is asked. Listening for
//! other computers, `hoppin serve` asks for a token: opening
//! `/?token=…` once sets a cookie, and scripts send
//! `Authorization: Bearer …`. In both cases requests that change something
//! are refused when another web site sends them.

use std::sync::Arc;

use axum::extract::{Request, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Json, Response};

use crate::ApiError;

/// A new random token (48 hexadecimal digits).
pub fn new_token() -> Result<String, String> {
    let mut bytes = [0u8; 24];
    getrandom::fill(&mut bytes).map_err(|e| format!("cannot make a token: {e}"))?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

/// Checks a token given by the user: it travels in a URL and a cookie.
pub fn check_token(token: &str) -> Result<(), String> {
    let plain = token
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    if plain && token.len() >= 16 {
        Ok(())
    } else {
        Err("the token must be 16 or more letters, digits, - or _".into())
    }
}

/// Compares without stopping at the first difference.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0, |d, (x, y)| d | (x ^ y)) == 0
}

fn text(headers: &HeaderMap, name: impl header::AsHeaderName) -> Option<&str> {
    headers.get(name).and_then(|v| v.to_str().ok())
}

/// Whether a browser says another web site (or another port here) sent this.
fn from_another_site(headers: &HeaderMap) -> bool {
    if let Some(site) = text(headers, "sec-fetch-site") {
        return !matches!(site, "same-origin" | "none");
    }
    // Sent over plain HTTP to another computer, only `Origin` is there.
    let Some(origin) = text(headers, header::ORIGIN) else {
        return false;
    };
    let authority = origin.split_once("://").map(|x| x.1);
    let host = text(headers, header::HOST);
    !matches!((authority, host), (Some(a), Some(h)) if a.eq_ignore_ascii_case(h))
}

/// The cookie's name: one per port, as cookies do not tell ports apart.
fn cookie_name(headers: &HeaderMap) -> String {
    let port = text(headers, header::HOST)
        .and_then(|h| h.rsplit_once(':'))
        .map(|x| x.1)
        .filter(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
        .unwrap_or("80");
    format!("hoppin_token_{port}")
}

fn signed_in(headers: &HeaderMap, token: &str) -> bool {
    let bearer = text(headers, header::AUTHORIZATION)
        .and_then(|v| v.strip_prefix("Bearer "))
        .is_some_and(|t| same(t.trim(), token));
    let name = cookie_name(headers);
    bearer
        || headers
            .get_all(header::COOKIE)
            .iter()
            .filter_map(|v| v.to_str().ok())
            .flat_map(|v| v.split(';'))
            .filter_map(|c| c.trim().split_once('='))
            .any(|(k, v)| k == name && same(v, token))
}

/// Health checks stay open: they say nothing about the data.
fn needs_token(path: &str) -> bool {
    path == "/metrics"
        || (path.starts_with("/api/") && !matches!(path, "/api/health" | "/api/ready"))
}

/// `/?token=…`: sets the cookie and drops the token from the address bar.
fn sign_in(req: &Request, token: &str) -> Option<Response> {
    let query = req.uri().query()?;
    let given = query.split('&').find_map(|p| p.strip_prefix("token="))?;
    if req.method() != Method::GET || !same(given, token) {
        return None;
    }
    let rest: Vec<&str> = query
        .split('&')
        .filter(|p| !p.starts_with("token="))
        .collect();
    // One leading slash: `//host` would leave this server.
    let mut to = format!("/{}", req.uri().path().trim_start_matches(['/', '\\']));
    if !rest.is_empty() {
        to = format!("{to}?{}", rest.join("&"));
    }
    let cookie = format!(
        "{}={token}; Path=/; HttpOnly; SameSite=Strict",
        cookie_name(req.headers())
    );
    let mut response = StatusCode::SEE_OTHER.into_response();
    let headers = response.headers_mut();
    headers.insert(header::LOCATION, HeaderValue::from_str(&to).ok()?);
    headers.insert(header::SET_COOKIE, HeaderValue::from_str(&cookie).ok()?);
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    Some(response)
}

fn refuse(status: StatusCode, why: &str) -> Response {
    (status, Json(ApiError::new(why.into()))).into_response()
}

pub(crate) async fn protect(
    State(token): State<Option<Arc<str>>>,
    req: Request,
    next: Next,
) -> Response {
    let reads = matches!(*req.method(), Method::GET | Method::HEAD | Method::OPTIONS);
    if !reads && from_another_site(req.headers()) {
        return refuse(
            StatusCode::FORBIDDEN,
            "requests from other web sites are refused",
        );
    }
    if let Some(token) = &token {
        if let Some(response) = sign_in(&req, token) {
            return response;
        }
        if needs_token(req.uri().path()) && !signed_in(req.headers(), token) {
            return refuse(
                StatusCode::UNAUTHORIZED,
                "open the address `hoppin serve` printed (it holds the token), or send `Authorization: Bearer <token>`",
            );
        }
    }
    next.run(req).await
}

/// Keeps other sites from framing the UI and clicking in it.
pub(crate) async fn security_headers(req: Request, next: Next) -> Response {
    let mut response = next.run(req).await;
    let headers = response.headers_mut();
    for (name, value) in [
        ("x-frame-options", "DENY"),
        ("content-security-policy", "frame-ancestors 'none'"),
        ("x-content-type-options", "nosniff"),
        ("referrer-policy", "same-origin"),
        ("cross-origin-resource-policy", "same-origin"),
    ] {
        headers.insert(name, HeaderValue::from_static(value));
    }
    response
}
