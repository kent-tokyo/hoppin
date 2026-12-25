//! Who may use the web API.
//!
//! On this computer only (the default) no sign-in is asked. Listening for
//! other computers, `hoppin serve` asks for a token: opening
//! `/?token=…` once sets a cookie, and scripts send
//! `Authorization: Bearer …`. In both cases requests that change something
//! are refused when another web site sends them.
//!
//! Once users were added (see [`crate::users`]) everyone signs in with a
//! name and a password instead of the token. An administrator may send any
//! request; anyone else only those of [`may_send`], so a new API route is
//! closed to them until it is listed there.

use std::sync::Arc;

use axum::extract::{Request, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Json, Response};

use crate::ApiError;
use crate::users::{User, Users};

/// How `hoppin serve` knows who may use the API.
#[derive(Clone)]
pub(crate) enum Access {
    /// Anyone who reaches it.
    Open,
    /// Whoever has the token.
    Token(Arc<str>),
    /// Users who signed in.
    Users(Arc<Users>),
}

/// Who sent a request; none: no users are kept, everything is allowed.
#[derive(Debug, Clone, Default)]
pub(crate) struct Who(pub(crate) Option<User>);

impl Who {
    pub(crate) fn admin(&self) -> bool {
        self.0.as_ref().is_none_or(|u| u.admin)
    }
}

/// Requests answered before signing in.
fn before_sign_in(path: &str) -> bool {
    matches!(path, "/api/me" | "/api/sign-in")
}

/// Whether `user`, not an administrator, may send a request.
fn may_send(user: &User, path: &str) -> bool {
    let own = matches!(path, "/api/me" | "/api/password" | "/api/sign-out");
    // What the editor asks about the definition it sends; no file or
    // database is read.
    let editor = matches!(
        path,
        "/api/pipeline/steps" | "/api/pipeline/compose" | "/api/pipeline/column-lineage"
    );
    // A password someone else chose is changed first.
    own || (!user.must_change && (editor || path.starts_with("/api/allowed/")))
}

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
fn cookie_name(headers: &HeaderMap, what: &str) -> String {
    let port = text(headers, header::HOST)
        .and_then(|h| h.rsplit_once(':'))
        .map(|x| x.1)
        .filter(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
        .unwrap_or("80");
    format!("hoppin_{what}_{port}")
}

fn cookie<'a>(headers: &'a HeaderMap, name: &str) -> impl Iterator<Item = &'a str> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .filter_map(|c| c.trim().split_once('='))
        .filter(move |(k, _)| *k == name)
        .map(|(_, v)| v)
}

/// The session a browser sent, if any.
pub(crate) fn session(headers: &HeaderMap) -> Option<String> {
    let name = cookie_name(headers, "session");
    cookie(headers, &name).next().map(str::to_string)
}

/// The cookie that keeps `session`; an empty one ends it.
pub(crate) fn session_cookie(headers: &HeaderMap, session: &str) -> String {
    let age = if session.is_empty() {
        0
    } else {
        crate::users::SESSION_MILLIS / 1000
    };
    // A proxy in front that talks HTTPS says so.
    let secure = if text(headers, "x-forwarded-proto") == Some("https") {
        "; Secure"
    } else {
        ""
    };
    format!(
        "{}={session}; Path=/; HttpOnly; SameSite=Strict; Max-Age={age}{secure}",
        cookie_name(headers, "session")
    )
}

fn signed_in(headers: &HeaderMap, token: &str) -> bool {
    let bearer = text(headers, header::AUTHORIZATION)
        .and_then(|v| v.strip_prefix("Bearer "))
        .is_some_and(|t| same(t.trim(), token));
    let name = cookie_name(headers, "token");
    bearer || cookie(headers, &name).any(|v| same(v, token))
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
        cookie_name(req.headers(), "token")
    );
    let mut response = StatusCode::SEE_OTHER.into_response();
    let headers = response.headers_mut();
    headers.insert(header::LOCATION, HeaderValue::from_str(&to).ok()?);
    headers.insert(header::SET_COOKIE, HeaderValue::from_str(&cookie).ok()?);
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    Some(response)
}

/// The user a request comes from, or the refusal to answer.
async fn user_of(
    users: &Users,
    path: &str,
    session: Option<String>,
) -> Result<Option<User>, Response> {
    let user = match session {
        Some(s) => users.of_session(&s).await.map_err(|e| {
            eprintln!("warning: {e}");
            refuse(
                StatusCode::INTERNAL_SERVER_ERROR,
                "the users file cannot be read; see the output of `hoppin serve`",
            )
        })?,
        None => None,
    };
    match user {
        None if before_sign_in(path) || !needs_token(path) => Ok(None),
        None => Err(refuse_as(
            StatusCode::UNAUTHORIZED,
            "sign_in",
            "sign in first",
        )),
        Some(u) if !needs_token(path) || path == "/api/sign-in" => Ok(Some(u)),
        Some(u) if may_send(&u, path) || (u.admin && !u.must_change) => Ok(Some(u)),
        Some(_) => Err(refuse_as(
            StatusCode::FORBIDDEN,
            "not_allowed",
            "you may not do this; ask an administrator of Hoppin",
        )),
    }
}

fn refuse_as(status: StatusCode, code: &'static str, why: &str) -> Response {
    let mut e = ApiError::new(why.into());
    e.code = Some(code);
    (status, Json(e)).into_response()
}

fn refuse(status: StatusCode, why: &str) -> Response {
    (status, Json(ApiError::new(why.into()))).into_response()
}

pub(crate) async fn protect(
    State(access): State<Access>,
    mut req: Request,
    next: Next,
) -> Response {
    let reads = matches!(*req.method(), Method::GET | Method::HEAD | Method::OPTIONS);
    if !reads && from_another_site(req.headers()) {
        return refuse(
            StatusCode::FORBIDDEN,
            "requests from other web sites are refused",
        );
    }
    let mut who = Who::default();
    if let Access::Token(token) = &access {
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
    if let Access::Users(users) = &access {
        let path = req.uri().path().to_string();
        match user_of(users, &path, session(req.headers())).await {
            Ok(user) => who = Who(user),
            Err(response) => return response,
        }
    }
    let name = who.0.as_ref().map(|u| u.name.clone());
    req.extensions_mut().insert(who);
    // Runs the request starts are noted under this name.
    crate::run::STARTED_BY.scope(name, next.run(req)).await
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
