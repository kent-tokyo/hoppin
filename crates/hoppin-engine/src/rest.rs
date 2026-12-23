//! `rest-input`: rows from a JSON web API, page by page.
//!
//! Each response is a JSON document; the rows are the array at `path` (or
//! the document itself). Pages follow, in this order of preference:
//! - `next`: a dotted path in the response to the next page's URL, or to a
//!   cursor sent back as `cursor-param`;
//! - `page-param`: a page number added to the URL, until a page has no rows;
//! - otherwise the `Link: <...>; rel="next"` header, when the API sends one.
//!
//! Requests that fail with HTTP 429 or 5xx, or time out, are tried again
//! (3 times, waiting `Retry-After` or 1, 2, 4 seconds). URLs in messages
//! leave out the query (it often holds a key); headers never appear.

use std::time::Duration;

use serde_json::Value as J;

/// How to call the API, from a `rest-input` step.
#[derive(Debug, Clone, Default)]
pub struct RestOptions {
    pub url: String,
    /// `GET` (default) or `POST`.
    pub method: Option<String>,
    pub headers: Vec<(String, String)>,
    /// Request body (POST), sent as JSON.
    pub body: Option<String>,
    /// Dotted path to the rows in each response.
    pub path: Option<String>,
    pub next: Option<String>,
    pub cursor_param: Option<String>,
    pub page_param: Option<String>,
    pub page_start: Option<i64>,
    pub max_pages: Option<u64>,
}

/// Pages fetched without `max-pages`.
pub const DEFAULT_MAX_PAGES: u64 = 1000;
pub(crate) const RETRIES: u32 = 3;

/// The URL without its query and fragment, for messages.
pub fn redact(url: &str) -> String {
    let cut = url.find(['?', '#']).unwrap_or(url.len());
    let base = &url[..cut];
    // Drop `user:password@`.
    match base.find("://") {
        Some(i) => {
            let rest = &base[i + 3..];
            let host_end = rest.find('/').unwrap_or(rest.len());
            match rest[..host_end].rfind('@') {
                Some(at) => format!("{}{}", &base[..i + 3], &rest[at + 1..]),
                None => base.to_string(),
            }
        }
        None => base.to_string(),
    }
}

/// Checks the settings before anything is fetched.
pub fn check(o: &RestOptions) -> Result<(), String> {
    if !(o.url.starts_with("http://") || o.url.starts_with("https://")) {
        return Err(format!(
            "url `{}` must start with https:// (or http://)",
            redact(&o.url)
        ));
    }
    match o.method.as_deref().map(str::to_ascii_uppercase).as_deref() {
        None | Some("GET") => {
            if o.body.is_some() {
                return Err("`body` is sent only with method = \"POST\"".into());
            }
        }
        Some("POST") => {}
        Some(m) => {
            return Err(format!(
                "method `{m}` is not supported; write method = \"GET\" or method = \"POST\""
            ));
        }
    }
    if o.next.is_some() && o.page_param.is_some() {
        return Err(
            "use either `next` (the response says where the next page is) or `page-param` (page numbers), not both"
                .into(),
        );
    }
    if o.cursor_param.is_some() && o.next.is_none() {
        return Err(
            "`cursor-param` needs `next`, the path to the cursor in the response, for example next = \"meta.next_cursor\""
                .into(),
        );
    }
    if o.page_start.is_some() && o.page_param.is_none() {
        return Err("`page-start` needs `page-param`, for example page-param = \"page\"".into());
    }
    if o.max_pages == Some(0) {
        return Err("`max-pages` must be 1 or more".into());
    }
    Ok(())
}

/// `url` with query parameter `key` set to `value`.
pub fn with_param(url: &str, key: &str, value: &str) -> String {
    let (base, frag) = match url.find('#') {
        Some(i) => (&url[..i], &url[i..]),
        None => (url, ""),
    };
    let (path, query) = match base.find('?') {
        Some(i) => (&base[..i], &base[i + 1..]),
        None => (base, ""),
    };
    let mut parts: Vec<String> = query
        .split('&')
        .filter(|p| !p.is_empty() && p.split('=').next() != Some(key))
        .map(str::to_string)
        .collect();
    parts.push(format!("{}={}", encode(key), encode(value)));
    format!("{path}?{}{frag}", parts.join("&"))
}

pub(crate) fn encode(s: &str) -> String {
    let mut o = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            o.push(b as char);
        } else {
            o.push_str(&format!("%{b:02X}"));
        }
    }
    o
}

/// `next` (absolute, `/path`, or `?query`) resolved against `current`.
pub(crate) fn resolve(current: &str, next: &str) -> String {
    let lower = next.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") {
        return next.to_string();
    }
    if next.starts_with("//") {
        let scheme = current.split("://").next().unwrap_or("https");
        return format!("{scheme}:{next}");
    }
    let origin_end = current
        .find("://")
        .map(|i| {
            i + 3
                + current[i + 3..]
                    .find(['/', '?', '#'])
                    .unwrap_or(current.len() - i - 3)
        })
        .unwrap_or(current.len());
    if next.starts_with('/') {
        format!("{}{next}", &current[..origin_end])
    } else if next.starts_with('?') {
        let cut = current.find(['?', '#']).unwrap_or(current.len());
        format!("{}{next}", &current[..cut])
    } else {
        let cut = current.find(['?', '#']).unwrap_or(current.len());
        let dir = current[..cut]
            .rfind('/')
            .filter(|&i| i >= origin_end)
            .map(|i| &current[..=i])
            .unwrap_or(&current[..origin_end]);
        if dir.ends_with('/') {
            format!("{dir}{next}")
        } else {
            format!("{dir}/{next}")
        }
    }
}

/// The `rel="next"` URL of a `Link` header.
fn link_next(header: &str) -> Option<String> {
    for part in header.split(',') {
        let (url, params) = part.split_once(';')?;
        let url = url.trim().strip_prefix('<')?.strip_suffix('>')?;
        if params.split(';').any(|p| {
            p.trim()
                .replace(' ', "")
                .eq_ignore_ascii_case("rel=\"next\"")
        }) {
            return Some(url.to_string());
        }
    }
    None
}

/// Fetches pages of rows.
pub struct Pager {
    o: RestOptions,
    agent: ureq::Agent,
    next_url: Option<String>,
    page: i64,
    fetched: u64,
}

impl Pager {
    pub fn new(o: RestOptions) -> Result<Pager, String> {
        check(&o)?;
        let agent: ureq::Agent = crate::redirect::manual(ureq::Agent::config_builder())
            .timeout_global(Some(Duration::from_secs(120)))
            .http_status_as_error(false)
            .build()
            .into();
        let page = o.page_start.unwrap_or(1);
        let first = match &o.page_param {
            Some(p) => with_param(&o.url, p, &page.to_string()),
            None => o.url.clone(),
        };
        Ok(Pager {
            o,
            agent,
            next_url: Some(first),
            page,
            fetched: 0,
        })
    }

    /// One request, tried again on 429, 5xx and time-outs. The body and the
    /// `Link` header.
    fn get(&self, url: &str) -> Result<(String, Option<String>), String> {
        let shown = redact(url);
        let post = self
            .o
            .method
            .as_deref()
            .map(str::to_ascii_uppercase)
            .as_deref()
            == Some("POST");
        let mut attempt = 0;
        loop {
            attempt += 1;
            let method = if post { "POST" } else { "GET" };
            let result = crate::redirect::follow(url, method, |at, trusted, method| {
                let own = trusted.then_some(&self.o.headers).into_iter().flatten();
                if method == "POST" {
                    let mut req = self
                        .agent
                        .post(at)
                        .header("User-Agent", concat!("hoppin/", env!("CARGO_PKG_VERSION")))
                        .header("Accept", "application/json")
                        .header("Content-Type", "application/json; charset=utf-8");
                    for (k, v) in own {
                        req = req.header(k.as_str(), v.as_str());
                    }
                    req.send(self.o.body.as_deref().unwrap_or(""))
                } else {
                    let mut req = self
                        .agent
                        .get(at)
                        .header("User-Agent", concat!("hoppin/", env!("CARGO_PKG_VERSION")))
                        .header("Accept", "application/json");
                    for (k, v) in own {
                        req = req.header(k.as_str(), v.as_str());
                    }
                    req.call()
                }
            });
            let wait = |retry_after: Option<u64>| {
                Duration::from_secs(retry_after.unwrap_or(1 << (attempt - 1)).min(60))
            };
            match result {
                Ok(mut r) => {
                    let status = r.status().as_u16();
                    let retry_after = r
                        .headers()
                        .get("retry-after")
                        .and_then(|v| v.to_str().ok())
                        .and_then(|v| v.trim().parse::<u64>().ok());
                    let link = r
                        .headers()
                        .get("link")
                        .and_then(|v| v.to_str().ok())
                        .map(str::to_string);
                    let body = r
                        .body_mut()
                        .with_config()
                        .limit(1 << 30)
                        .read_to_string()
                        .map_err(|e| format!("{shown}: reading the response failed: {e}"))?;
                    if (200..300).contains(&status) {
                        return Ok((body, link));
                    }
                    if (status == 429 || status >= 500) && attempt <= RETRIES {
                        std::thread::sleep(wait(retry_after));
                        continue;
                    }
                    let snippet: String = body.chars().take(200).collect();
                    let hint = match status {
                        401 | 403 => {
                            " (check the token in `headers`, for example headers = { Authorization = \"Bearer ${API_TOKEN}\" })"
                        }
                        404 => " (check the URL)",
                        _ => "",
                    };
                    return Err(format!(
                        "{shown} answered HTTP {status}{hint}: {}",
                        snippet.trim()
                    ));
                }
                Err(e) => {
                    let timeout = matches!(e, ureq::Error::Timeout(_));
                    if timeout && attempt <= RETRIES {
                        std::thread::sleep(wait(None));
                        continue;
                    }
                    return Err(format!(
                        "{shown} could not be reached ({})",
                        match e {
                            ureq::Error::Timeout(_) => "timed out".to_string(),
                            ureq::Error::HostNotFound => "host not found".to_string(),
                            ureq::Error::Io(e) => e.kind().to_string(),
                            other => other.to_string(),
                        }
                    ));
                }
            }
        }
    }

    /// The next page's rows; `None` after the last page.
    pub fn next_page(&mut self) -> Result<Option<Vec<J>>, String> {
        let Some(url) = self.next_url.take() else {
            return Ok(None);
        };
        let max = self.o.max_pages.unwrap_or(DEFAULT_MAX_PAGES);
        if self.fetched >= max {
            return Err(format!(
                "stopped after {max} pages and the API still has more; raise max-pages (for example max-pages = {})",
                max * 10
            ));
        }
        let (body, link) = self.get(&url)?;
        self.fetched += 1;
        let shown = redact(&url);
        let doc: J = serde_json::from_str(body.trim_start_matches('\u{feff}')).map_err(|e| {
            format!(
                "{shown}: the response is not JSON ({e}); it starts with: {}",
                body.chars().take(80).collect::<String>()
            )
        })?;
        let next_value = self.o.next.as_deref().map(|p| {
            crate::json::value_at(&doc, p).and_then(|v| match v {
                J::String(s) if !s.is_empty() => Some(s.clone()),
                J::Number(n) => Some(n.to_string()),
                _ => None,
            })
        });
        let items = crate::json::items_at(doc, self.o.path.as_deref())
            .map_err(|e| format!("{shown}: {e}"))?;
        self.next_url = if let Some(next) = next_value {
            next.map(|v| match &self.o.cursor_param {
                Some(param) => with_param(&self.o.url, param, &v),
                None => resolve(&url, &v),
            })
        } else if let Some(param) = &self.o.page_param {
            if items.is_empty() {
                None
            } else {
                self.page += 1;
                Some(with_param(&self.o.url, param, &self.page.to_string()))
            }
        } else {
            link.as_deref()
                .and_then(link_next)
                .map(|n| resolve(&url, &n))
        };
        let sends_own = !self.o.headers.is_empty() || self.o.body.is_some();
        if let Some(next) = &self.next_url
            && sends_own
            && !crate::redirect::same_origin(&self.o.url, next)
        {
            return Err(format!(
                "{shown}: the next page is on another server ({}); `headers` and `body` are only sent to the server in `url`",
                redact(next)
            ));
        }
        if self.next_url.as_deref() == Some(url.as_str()) {
            return Err(format!(
                "{shown}: the next page is the same URL; check `next` / `cursor-param`"
            ));
        }
        Ok(Some(items))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn params_and_links() {
        assert_eq!(
            with_param("https://a.test/x?page=1&q=a b", "page", "2"),
            "https://a.test/x?q=a b&page=2"
        );
        assert_eq!(
            with_param("https://a.test/x", "cursor", "ab/c="),
            "https://a.test/x?cursor=ab%2Fc%3D"
        );
        assert_eq!(
            resolve("https://a.test/v1/items?p=1", "/v1/items?p=2"),
            "https://a.test/v1/items?p=2"
        );
        assert_eq!(
            resolve("https://a.test/v1/items?p=1", "?p=2"),
            "https://a.test/v1/items?p=2"
        );
        assert_eq!(
            resolve("https://a.test/v1/items", "more"),
            "https://a.test/v1/more"
        );
        assert_eq!(
            link_next(
                r#"<https://a.test/x?page=2>; rel="next", <https://a.test/x?page=9>; rel="last""#
            ),
            Some("https://a.test/x?page=2".into())
        );
        assert_eq!(link_next(r#"<https://a.test/x?page=9>; rel="last""#), None);
        assert_eq!(
            redact("https://user:pw@a.test/x?key=secret"),
            "https://a.test/x"
        );
    }

    #[test]
    fn checks() {
        let base = RestOptions {
            url: "https://a.test/x".into(),
            ..RestOptions::default()
        };
        assert!(check(&base).is_ok());
        let bad = RestOptions {
            url: "a.test/x".into(),
            ..base.clone()
        };
        assert!(check(&bad).unwrap_err().contains("https://"));
        let bad = RestOptions {
            cursor_param: Some("cursor".into()),
            ..base.clone()
        };
        assert!(check(&bad).unwrap_err().contains("needs `next`"));
        let bad = RestOptions {
            method: Some("PUT".into()),
            ..base.clone()
        };
        assert!(check(&bad).unwrap_err().contains("not supported"));
        let bad = RestOptions {
            body: Some("{}".into()),
            ..base
        };
        assert!(check(&bad).unwrap_err().contains("POST"));
    }
}
