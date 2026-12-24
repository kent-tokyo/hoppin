//! Files on a web server: `file = "https://..."` in an input step.
//!
//! The file is downloaded to the run's temporary folder before the run
//! opens it, like `s3://` and `sftp://` files. Requests that fail with
//! HTTP 429 or 5xx, or time out, are tried again (3 times, waiting
//! `Retry-After` or 1, 2, 4 seconds). Messages show the URL without its
//! query (it often holds a key) and never show headers.

use std::io::Write;
use std::path::Path;
use std::time::Duration;

use crate::rest::{RETRIES, redact};

/// A file at an `http://` or `https://` URL.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WebFile {
    pub url: String,
    /// Request headers, usually `Authorization = "Bearer ${API_TOKEN}"`.
    pub headers: Vec<(String, String)>,
}

impl WebFile {
    /// `None` when `s` is not a web URL.
    pub fn parse(s: &str) -> Option<Result<WebFile, String>> {
        let lower = s.get(..8).unwrap_or(s).to_ascii_lowercase();
        if !(lower.starts_with("https://") || lower.starts_with("http://")) {
            return None;
        }
        let after = &s[s.find("://").unwrap_or(0) + 3..];
        let host_end = after.find(['/', '?', '#']).unwrap_or(after.len());
        if after[..host_end]
            .rsplit('@')
            .next()
            .unwrap_or("")
            .is_empty()
        {
            return Some(Err(format!(
                "`{}` has no host; write https://example.com/data/file.csv",
                redact(s)
            )));
        }
        Some(Ok(WebFile {
            url: s.to_string(),
            headers: Vec::new(),
        }))
    }

    /// The last part of the URL's path, or `download` when the URL ends
    /// with `/`; only used for the name of the temporary copy.
    pub fn file_name(&self) -> &str {
        let base = &self.url[..self.url.find(['?', '#']).unwrap_or(self.url.len())];
        let after = &base[base.find("://").map(|i| i + 3).unwrap_or(0)..];
        let path = after.find('/').map(|i| &after[i..]).unwrap_or("");
        let name = path.rsplit('/').next().unwrap_or("");
        if name.is_empty()
            || name.starts_with('.')
            || name
                .chars()
                .any(|c| matches!(c, '\\' | ':' | '*' | '"' | '<' | '>' | '|' | '%'))
        {
            "download"
        } else {
            name
        }
    }

    /// Saves the response body to `to`.
    pub fn download(&self, to: &Path) -> Result<(), String> {
        let shown = redact(&self.url);
        let agent: ureq::Agent = crate::redirect::manual(ureq::Agent::config_builder())
            .timeout_connect(Some(Duration::from_secs(30)))
            .timeout_recv_response(Some(Duration::from_secs(120)))
            .timeout_recv_body(Some(Duration::from_secs(3600)))
            .http_status_as_error(false)
            .build()
            .into();
        let mut attempt = 0;
        loop {
            attempt += 1;
            let wait = |retry_after: Option<u64>| {
                Duration::from_secs(retry_after.unwrap_or(1 << (attempt - 1)).min(60))
            };
            let sent = crate::redirect::follow(&self.url, "GET", |at, trusted, _| {
                let mut req = agent
                    .get(at)
                    .header("User-Agent", concat!("hoppin/", env!("CARGO_PKG_VERSION")));
                for (k, v) in trusted.then_some(&self.headers).into_iter().flatten() {
                    req = req.header(k.as_str(), v.as_str());
                }
                req.call()
            });
            match sent {
                Ok(mut r) => {
                    let status = r.status().as_u16();
                    if (200..300).contains(&status) {
                        let mut file = std::fs::File::create(to)
                            .map_err(|e| format!("{}: {e}", to.display()))?;
                        let mut body = r.body_mut().with_config().limit(u64::MAX).reader();
                        match std::io::copy(&mut body, &mut file) {
                            Ok(_) => {}
                            Err(e) if attempt <= RETRIES && is_timeout(&e) => {
                                std::thread::sleep(wait(None));
                                continue;
                            }
                            Err(e) => {
                                return Err(format!("{shown}: the download stopped ({e})"));
                            }
                        }
                        file.flush().map_err(|e| format!("{}: {e}", to.display()))?;
                        return Ok(());
                    }
                    let retry_after = r
                        .headers()
                        .get("retry-after")
                        .and_then(|v| v.to_str().ok())
                        .and_then(|v| v.trim().parse::<u64>().ok());
                    if (status == 429 || status >= 500) && attempt <= RETRIES {
                        std::thread::sleep(wait(retry_after));
                        continue;
                    }
                    let body = r
                        .body_mut()
                        .with_config()
                        .limit(64 * 1024)
                        .read_to_string()
                        .unwrap_or_default();
                    let snippet: String = body.trim().chars().take(200).collect();
                    let hint = match status {
                        401 | 403 => {
                            " (check the token in `headers`, for example headers = { Authorization = \"Bearer ${API_TOKEN}\" })"
                        }
                        404 => " (check the URL)",
                        429 => " (too many requests; still refused after 3 tries)",
                        _ => "",
                    };
                    let tail = if snippet.is_empty() {
                        String::new()
                    } else {
                        format!(": {snippet}")
                    };
                    return Err(format!("{shown} answered HTTP {status}{hint}{tail}"));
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
                            other => redact(&other.to_string()),
                        }
                    ));
                }
            }
        }
    }
}

fn is_timeout(e: &std::io::Error) -> bool {
    matches!(
        e.kind(),
        std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock
    ) || e.to_string().contains("timeout")
}

impl std::fmt::Display for WebFile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&redact(&self.url))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Read};
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};

    #[test]
    fn urls() {
        assert_eq!(WebFile::parse("data/a.csv"), None);
        assert_eq!(WebFile::parse("s3://b/a.csv"), None);
        let f = WebFile::parse("https://user:pw@example.com/data/売上.csv?key=SECRET")
            .unwrap()
            .unwrap();
        assert_eq!(f.file_name(), "売上.csv");
        assert_eq!(f.to_string(), "https://example.com/data/売上.csv");
        let f = WebFile::parse("HTTP://example.com/export?id=3")
            .unwrap()
            .unwrap();
        assert_eq!(f.file_name(), "export");
        for (u, name) in [
            ("https://example.com", "download"),
            ("https://example.com/", "download"),
            ("https://example.com/a/", "download"),
            ("https://example.com/%2e%2e", "download"),
            ("https://example.com/..", "download"),
        ] {
            assert_eq!(WebFile::parse(u).unwrap().unwrap().file_name(), name, "{u}");
        }
        let e = WebFile::parse("https:///a.csv?token=SECRET")
            .unwrap()
            .unwrap_err();
        assert!(e.contains("no host") && !e.contains("SECRET"), "{e}");
    }

    /// A server that answers each connection with the next of `answers`
    /// and records the request heads.
    fn serve(answers: Vec<String>) -> (String, Arc<Mutex<Vec<String>>>) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = l.local_addr().unwrap();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let s = seen.clone();
        std::thread::spawn(move || {
            for a in answers {
                let (mut c, _) = l.accept().unwrap();
                let mut r = BufReader::new(c.try_clone().unwrap());
                let mut head = String::new();
                loop {
                    let mut line = String::new();
                    if r.read_line(&mut line).unwrap() == 0 || line == "\r\n" {
                        break;
                    }
                    head.push_str(&line);
                }
                s.lock().unwrap().push(head);
                std::io::Write::write_all(&mut c, a.as_bytes()).unwrap();
                let _ = c.shutdown(std::net::Shutdown::Both);
                let mut rest = Vec::new();
                let _ = r.read_to_end(&mut rest);
            }
        });
        (format!("http://{addr}"), seen)
    }

    fn ok(body: &str) -> String {
        format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
    }

    #[test]
    fn downloads_with_headers_and_retries() {
        let (base, seen) = serve(vec![
            "HTTP/1.1 503 Busy\r\nRetry-After: 0\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                .into(),
            ok("id,名前\n1,あ\n"),
        ]);
        let dir = crate::remote::Staging::new().unwrap();
        let to = dir.path(
            1,
            &crate::remote::Remote::Web(WebFile::parse("https://h/a.csv").unwrap().unwrap()),
        );
        crate::remote::prepare_parent(&to).unwrap();
        let f = WebFile {
            url: format!("{base}/a.csv?key=x"),
            headers: vec![("Authorization".into(), "Bearer T0KEN".into())],
        };
        f.download(&to).unwrap();
        assert_eq!(std::fs::read_to_string(&to).unwrap(), "id,名前\n1,あ\n");
        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), 2);
        assert!(seen[1].starts_with("GET /a.csv?key=x "), "{}", seen[1]);
        assert!(
            seen[1]
                .to_ascii_lowercase()
                .contains("authorization: bearer t0ken"),
            "{}",
            seen[1]
        );
    }

    #[test]
    fn friendly_errors() {
        let (base, _) = serve(vec![
            "HTTP/1.1 401 Unauthorized\r\nContent-Length: 12\r\nConnection: close\r\n\r\nbad token!!!"
                .into(),
        ]);
        let dir = std::env::temp_dir();
        let f = WebFile {
            url: format!("{base}/a.csv?key=SECRET"),
            headers: vec![("Authorization".into(), "Bearer HIDDEN".into())],
        };
        let e = f
            .download(&dir.join("hoppin-never-written.csv"))
            .unwrap_err();
        assert!(e.contains("HTTP 401") && e.contains("headers"), "{e}");
        assert!(!e.contains("SECRET") && !e.contains("HIDDEN"), "{e}");
    }

    #[test]
    fn a_redirect_elsewhere_does_not_take_the_headers() {
        let (other, seen_other) = serve(vec![ok("id\n1\n")]);
        let (base, seen) = serve(vec![format!(
            "HTTP/1.1 302 Found\r\nLocation: {other}/b.csv\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        )]);
        let dir = crate::remote::Staging::new().unwrap();
        let to = dir.path(
            1,
            &crate::remote::Remote::Web(WebFile::parse("https://h/a.csv").unwrap().unwrap()),
        );
        crate::remote::prepare_parent(&to).unwrap();
        let f = WebFile {
            url: format!("{base}/a.csv"),
            headers: vec![("X-API-Key".into(), "SECRET".into())],
        };
        f.download(&to).unwrap();
        assert_eq!(std::fs::read_to_string(&to).unwrap(), "id\n1\n");
        assert!(
            seen.lock().unwrap()[0]
                .to_ascii_lowercase()
                .contains("x-api-key")
        );
        let elsewhere = seen_other.lock().unwrap()[0].to_ascii_lowercase();
        assert!(!elsewhere.contains("x-api-key"), "{elsewhere}");
    }
}
