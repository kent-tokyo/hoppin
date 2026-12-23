//! Redirects for requests that carry headers the user wrote.
//!
//! ureq follows a redirect with every header except `Authorization`, so an
//! API key in `X-API-Key` would reach whatever host the answer names. Agents
//! here are built with `max_redirects(0)` and follow with [`follow`], which
//! leaves those headers out once the redirect leaves the configured origin.

use ureq::Body;
use ureq::config::ConfigBuilder;
use ureq::http::{Response, Uri};
use ureq::typestate::AgentScope;

const MAX_REDIRECTS: usize = 10;

/// Makes the agent hand 3xx answers back instead of following them.
pub(crate) fn manual(builder: ConfigBuilder<AgentScope>) -> ConfigBuilder<AgentScope> {
    builder.max_redirects(0).max_redirects_will_error(false)
}

/// Whether `b` is the same scheme, host and port as `a`. Going from
/// `http` to `https` on the usual ports of one host also counts.
pub(crate) fn same_origin(a: &str, b: &str) -> bool {
    fn parts(s: &str) -> Option<(String, String, u16)> {
        let uri: Uri = s.parse().ok()?;
        let scheme = uri.scheme_str()?.to_ascii_lowercase();
        let port = uri
            .port_u16()
            .unwrap_or(if scheme == "https" { 443 } else { 80 });
        Some((scheme, uri.host()?.to_ascii_lowercase(), port))
    }
    match (parts(a), parts(b)) {
        (Some((s1, h1, p1)), Some((s2, h2, p2))) => {
            h1 == h2
                && ((s1 == s2 && p1 == p2)
                    || (s1 == "http" && s2 == "https" && p1 == 80 && p2 == 443))
        }
        _ => false,
    }
}

/// Sends the request for `url` and for each redirect. `send` gets the URL,
/// whether the user's headers (and body) may go with it, and the method.
pub(crate) fn follow(
    url: &str,
    method: &str,
    mut send: impl FnMut(&str, bool, &str) -> Result<Response<Body>, ureq::Error>,
) -> Result<Response<Body>, ureq::Error> {
    let mut at = url.to_string();
    let mut method = method.to_string();
    let mut trusted = true;
    for _ in 0..=MAX_REDIRECTS {
        let response = send(&at, trusted, &method)?;
        let status = response.status().as_u16();
        let reads = matches!(method.as_str(), "GET" | "HEAD" | "OPTIONS");
        // 307 and 308 ask for the same request again; a body is not resent.
        let keeps_method = matches!(status, 307 | 308);
        if !matches!(status, 301 | 302 | 303 | 307 | 308) || (keeps_method && !reads) {
            return Ok(response);
        }
        let Some(location) = response
            .headers()
            .get("location")
            .and_then(|v| v.to_str().ok())
        else {
            return Ok(response);
        };
        let next = crate::rest::resolve(&at, location);
        trusted &= same_origin(url, &next);
        if !reads {
            method = "GET".into();
        }
        at = next;
    }
    Err(ureq::Error::TooManyRedirects)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn origins() {
        assert!(same_origin("https://a.test/x", "https://A.test:443/y"));
        assert!(same_origin("http://a.test/x", "https://a.test/y"));
        assert!(!same_origin("https://a.test/x", "http://a.test/y"));
        assert!(!same_origin("https://a.test/x", "https://b.test/x"));
        assert!(!same_origin("https://a.test/x", "https://a.test:8443/x"));
        assert!(!same_origin("https://a.test/x", "https://a.test.evil/x"));
        assert!(!same_origin("https://a.test/x", "nonsense"));
    }
}
