//! `http`: one web request per row (Apache Hop's REST client), with the
//! response body, status code and time added as columns.

use std::time::{Duration, Instant};

use hoppin_core::data::{DataError, DataType, Field, Location, Row, Schema, Value};

use crate::transform::{Outcome, Transform};

/// Settings of an `http` step.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct HttpOptions {
    /// The URL for every row; or
    pub url: Option<String>,
    /// the column that holds each row's URL.
    pub url_column: Option<String>,
    /// `GET` (default), `POST`, `PUT`, `PATCH`, `DELETE`, `HEAD`, `OPTIONS`,
    /// or a server's own method (`LIST`).
    pub method: Option<String>,
    /// The column that holds each row's method.
    pub method_column: Option<String>,
    pub headers: Vec<(String, String)>,
    /// Headers taken from columns: (header, column).
    pub header_columns: Vec<(String, String)>,
    /// Query parameters: (parameter, column).
    pub params: Vec<(String, String)>,
    /// The column sent as the request body.
    pub body_column: Option<String>,
    /// Fields of a form-encoded body, from columns: (field, column).
    pub form_columns: Vec<(String, String)>,
    /// `Content-Type` of the body (default `application/json`).
    pub content_type: Option<String>,
    /// Column for the response body (default `result`).
    pub result: Option<String>,
    /// Column for the HTTP status code.
    pub status: Option<String>,
    /// Column for the response time in milliseconds.
    pub time: Option<String>,
    /// Column for the response headers (a JSON object).
    pub response_headers: Option<String>,
    pub connect_timeout_ms: Option<u64>,
    pub read_timeout_ms: Option<u64>,
    pub no_retry: bool,
    pub hide_endpoint: bool,
    /// Fail the pipeline on request errors or non-success HTTP responses.
    pub fail_on_error: bool,
    /// Refuse to send a missing or empty body.
    pub require_body: bool,
}

pub const METHODS: &[&str] = &["GET", "POST", "PUT", "PATCH", "DELETE", "HEAD", "OPTIONS"];

/// Checks the settings that do not depend on the rows.
pub fn check(o: &HttpOptions) -> Result<(), String> {
    if o.body_column.is_some() && !o.form_columns.is_empty() {
        return Err("set `body-column` or `form-columns`, not both".into());
    }
    if o.require_body && o.body_column.is_none() {
        return Err("require-body needs a body-column".into());
    }
    match (&o.url, &o.url_column) {
        (None, None) => {
            return Err(
                "set `url` (the same URL for every row) or `url-column` (a column with the URL)"
                    .into(),
            );
        }
        (Some(_), Some(_)) => return Err("set `url` or `url-column`, not both".into()),
        (Some(u), None) if !u.contains("${") => {
            let l = u.to_ascii_lowercase();
            if !l.starts_with("http://") && !l.starts_with("https://") {
                return Err(if o.hide_endpoint {
                    "`url` must start with http:// or https://".into()
                } else {
                    format!("`url` must start with http:// or https://, not `{u}`")
                });
            }
        }
        _ => {}
    }
    if o.method.is_some() && o.method_column.is_some() {
        return Err("set `method` or `method-column`, not both".into());
    }
    if let Some(m) = &o.method {
        method(m)?;
    }
    Ok(())
}

/// Whether `m` can be sent as a request method: a common one, or another
/// HTTP token (a server's own method such as `LIST` or `PROPFIND`).
pub fn is_method(m: &str) -> bool {
    let m = m.trim();
    !m.is_empty()
        && m.chars()
            .all(|c| c.is_ascii_alphanumeric() || "!#$%&'*+-.^_`|~".contains(c))
}

fn method(m: &str) -> Result<String, String> {
    let up = m.trim().to_ascii_uppercase();
    if is_method(&up) {
        Ok(up)
    } else {
        Err(format!(
            "the method `{m}` is not a valid HTTP method (common ones: {})",
            METHODS.join(", ")
        ))
    }
}

/// The `http` transform.
pub struct Http {
    o: HttpOptions,
    step: String,
    agent: ureq::Agent,
    url_at: Option<usize>,
    method_at: Option<usize>,
    body_at: Option<usize>,
    form_at: Vec<(String, usize)>,
    params_at: Vec<(String, usize)>,
    headers_at: Vec<(String, usize)>,
}

impl Http {
    pub fn new(step: &str, o: HttpOptions) -> Result<Http, String> {
        check(&o)?;
        let mut builder =
            crate::redirect::manual(ureq::Agent::config_builder()).http_status_as_error(false);
        if let Some(ms) = o.connect_timeout_ms {
            builder = builder.timeout_connect((ms > 0).then(|| Duration::from_millis(ms)));
        }
        if let Some(ms) = o.read_timeout_ms {
            builder = builder.timeout_per_read((ms > 0).then(|| Duration::from_millis(ms)));
        }
        if o.connect_timeout_ms.is_none() && o.read_timeout_ms.is_none() {
            builder = builder.timeout_global(Some(Duration::from_secs(120)));
        }
        let agent = builder.build().into();
        Ok(Http {
            o,
            step: step.to_string(),
            agent,
            url_at: None,
            method_at: None,
            body_at: None,
            form_at: Vec::new(),
            params_at: Vec::new(),
            headers_at: Vec::new(),
        })
    }

    /// One request, tried again on 429, 5xx and time-outs: status, body
    /// and the response headers as a JSON object.
    fn send(
        &self,
        method: &str,
        url: &str,
        body: Option<&str>,
        row_headers: &[(String, String)],
    ) -> Result<(u16, String, String), String> {
        let shown = if self.o.hide_endpoint {
            "HTTP endpoint".into()
        } else {
            crate::rest::redact(url)
        };
        let retries = if self.o.no_retry {
            0
        } else {
            crate::rest::RETRIES
        };
        let mut attempt = 0;
        loop {
            attempt += 1;
            // Check the request once, so a bad URL or header is named.
            let request = |at: &str, trusted: bool, method: &str| {
                let mut req = ureq::http::Request::builder()
                    .method(method)
                    .uri(at)
                    .header("User-Agent", concat!("hoppin/", env!("CARGO_PKG_VERSION")));
                if body.is_some() {
                    req = req.header(
                        "Content-Type",
                        self.o.content_type.as_deref().unwrap_or(
                            if self.o.form_columns.is_empty() {
                                "application/json; charset=utf-8"
                            } else {
                                "application/x-www-form-urlencoded; charset=utf-8"
                            },
                        ),
                    );
                }
                let own = self.o.headers.iter().chain(row_headers);
                for (k, v) in trusted.then_some(own).into_iter().flatten() {
                    req = req.header(k.as_str(), v.as_str());
                }
                let body = body.filter(|_| trusted).unwrap_or("");
                req.body(body.to_string())
            };
            request(url, true, method).map_err(|e| {
                if self.o.hide_endpoint {
                    "invalid HTTP request".into()
                } else {
                    format!("{shown}: {e}")
                }
            })?;
            let sent = crate::redirect::follow(url, method, |at, trusted, method| {
                self.agent.run(request(at, trusted, method)?)
            });
            match sent {
                Ok(mut r) => {
                    let status = r.status().as_u16();
                    let retry_after = r
                        .headers()
                        .get("retry-after")
                        .and_then(|v| v.to_str().ok())
                        .and_then(|v| v.trim().parse::<u64>().ok());
                    if (status == 429 || status >= 500) && attempt <= retries {
                        std::thread::sleep(crate::rest::retry_wait(attempt, retry_after));
                        continue;
                    }
                    let mut hs = serde_json::Map::new();
                    for (k, v) in r.headers() {
                        hs.insert(
                            k.as_str().to_string(),
                            serde_json::Value::String(String::from_utf8_lossy(v.as_bytes()).into()),
                        );
                    }
                    let text = if method == "HEAD" {
                        String::new()
                    } else {
                        let content_type = r
                            .headers()
                            .get("content-type")
                            .and_then(|v| v.to_str().ok())
                            .map(str::to_string);
                        let failed = |e: String| {
                            if self.o.hide_endpoint {
                                "reading the HTTP response failed".to_string()
                            } else {
                                format!("{shown}: reading the response failed: {e}")
                            }
                        };
                        let bytes = match r.body_mut().with_config().limit(1 << 30).read_to_vec() {
                            Ok(b) => b,
                            // Only a request that changes nothing is sent again.
                            Err(_) if attempt <= retries && method == "GET" => {
                                std::thread::sleep(crate::rest::retry_wait(attempt, None));
                                continue;
                            }
                            Err(e) => return Err(failed(e.to_string())),
                        };
                        crate::rest::body_text(content_type.as_deref(), bytes).map_err(failed)?
                    };
                    return Ok((status, text, serde_json::Value::Object(hs).to_string()));
                }
                Err(e) => {
                    let timeout = matches!(e, ureq::Error::Timeout(_));
                    if timeout && attempt <= retries {
                        std::thread::sleep(crate::rest::retry_wait(attempt, None));
                        continue;
                    }
                    return Err(format!(
                        "{shown} could not be reached ({})",
                        match e {
                            ureq::Error::Timeout(_) => "timed out".to_string(),
                            ureq::Error::HostNotFound => "host not found".to_string(),
                            ureq::Error::Io(e) => e.kind().to_string(),
                            _ if self.o.hide_endpoint => "request failed".into(),
                            other => other.to_string(),
                        }
                    ));
                }
            }
        }
    }
}

fn find(input: &Schema, name: &str) -> Result<usize, DataError> {
    input.index_of(name).ok_or_else(|| {
        DataError::new(
            Location::default(),
            crate::suggest::unknown_column(name, input),
        )
    })
}

impl Transform for Http {
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        self.url_at = self
            .o
            .url_column
            .as_deref()
            .map(|c| find(input, c))
            .transpose()?;
        self.method_at = self
            .o
            .method_column
            .as_deref()
            .map(|c| find(input, c))
            .transpose()?;
        self.body_at = self
            .o
            .body_column
            .as_deref()
            .map(|c| find(input, c))
            .transpose()?;
        self.form_at = self
            .o
            .form_columns
            .iter()
            .map(|(p, c)| Ok((p.clone(), find(input, c)?)))
            .collect::<Result<_, DataError>>()?;
        self.params_at = self
            .o
            .params
            .iter()
            .map(|(p, c)| Ok((p.clone(), find(input, c)?)))
            .collect::<Result<_, DataError>>()?;
        self.headers_at = self
            .o
            .header_columns
            .iter()
            .map(|(h, c)| Ok((h.clone(), find(input, c)?)))
            .collect::<Result<_, DataError>>()?;
        let mut out = input.clone();
        let mut add = |name: &str, ty: DataType| {
            if out.index_of(name).is_some() {
                return Err(DataError::new(
                    Location::default(),
                    format!(
                        "step `{}`: column `{name}` already exists; name the response column differently",
                        self.step
                    ),
                ));
            }
            out.fields.push(Field {
                name: name.to_string(),
                ty,
                nullable: true,
            });
            Ok(())
        };
        add(
            self.o.result.as_deref().unwrap_or("result"),
            DataType::String,
        )?;
        if let Some(s) = &self.o.status {
            add(s, DataType::Integer)?;
        }
        if let Some(t) = &self.o.time {
            add(t, DataType::Integer)?;
        }
        if let Some(h) = &self.o.response_headers {
            add(h, DataType::String)?;
        }
        Ok(out)
    }

    fn apply(&mut self, mut row: Row) -> Result<Outcome, DataError> {
        let reject = |row: Row, reason: String, column: Option<String>| {
            if self.o.fail_on_error {
                return Err(DataError::new(
                    Location::default().with_row(row.row),
                    reason,
                ));
            }
            Ok(Outcome::Reject {
                row,
                reason,
                column,
            })
        };
        let mut url = match (self.url_at, &self.o.url) {
            (Some(i), _) => {
                let u = row.values[i].to_string();
                if u.trim().is_empty() {
                    return reject(row, "the URL is empty".into(), self.o.url_column.clone());
                }
                u
            }
            (None, Some(u)) => u.clone(),
            (None, None) => unreachable!("checked in new"),
        };
        for (p, i) in &self.params_at {
            if !row.values[*i].is_null() {
                url = crate::rest::with_param(&url, p, &row.values[*i].to_string());
            }
        }
        let method = match self.method_at {
            Some(i) => match method(&row.values[i].to_string()) {
                Ok(m) => m,
                Err(e) => return reject(row, e, self.o.method_column.clone()),
            },
            None => method(self.o.method.as_deref().unwrap_or("GET"))
                .map_err(|e| DataError::new(Location::default(), e))?,
        };
        let body = self
            .body_at
            .map(|i| row.values[i].clone())
            .filter(|v| !v.is_null())
            .map(|v| v.to_string());
        let body = if self.form_at.is_empty() {
            body
        } else {
            let fields: Vec<String> = self
                .form_at
                .iter()
                .filter(|(_, i)| !row.values[*i].is_null())
                .map(|(p, i)| {
                    format!(
                        "{}={}",
                        crate::rest::encode(p),
                        crate::rest::encode(&row.values[*i].to_string())
                    )
                })
                .collect();
            Some(fields.join("&"))
        };
        if self.o.require_body && body.as_deref().is_none_or(str::is_empty) {
            return Err(DataError::new(
                Location::default().with_row(row.row),
                "HTTP request body is empty",
            ));
        }
        let row_headers: Vec<(String, String)> = self
            .headers_at
            .iter()
            .filter(|(_, i)| !row.values[*i].is_null())
            .map(|(h, i)| (h.clone(), row.values[*i].to_string()))
            .collect();
        let started = Instant::now();
        match self.send(&method, &url, body.as_deref(), &row_headers) {
            Ok((status, text, headers)) => {
                if self.o.fail_on_error && !(200..300).contains(&status) {
                    return Err(DataError::new(
                        Location::default().with_row(row.row),
                        format!("HTTP request returned status {status}"),
                    ));
                }
                row.values.push(Value::Text(text));
                if self.o.status.is_some() {
                    row.values.push(Value::Int(i64::from(status)));
                }
                if self.o.time.is_some() {
                    row.values
                        .push(Value::Int(started.elapsed().as_millis() as i64));
                }
                if self.o.response_headers.is_some() {
                    row.values.push(Value::Text(headers));
                }
                Ok(Outcome::Keep(row))
            }
            Err(e) => reject(row, e, None),
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn custom_methods() {
        assert_eq!(super::method("list").unwrap(), "LIST");
        assert_eq!(super::method("PROPFIND").unwrap(), "PROPFIND");
        assert!(super::method("GET X").is_err());
        assert!(super::method("").is_err());
    }

    use super::*;

    #[test]
    fn settings_are_checked() {
        let o = HttpOptions::default();
        assert!(check(&o).unwrap_err().contains("url-column"));
        let o = HttpOptions {
            url: Some("ftp://x".into()),
            ..Default::default()
        };
        assert!(check(&o).unwrap_err().contains("http://"));
        let o = HttpOptions {
            url: Some("https://x".into()),
            method: Some("FE TCH".into()),
            ..Default::default()
        };
        assert!(check(&o).unwrap_err().contains("GET, POST"));
        let o = HttpOptions {
            url: Some("${API}/x".into()),
            method: Some("post".into()),
            ..Default::default()
        };
        assert!(check(&o).is_ok());
    }

    #[test]
    fn required_body_stops_before_any_http_request() {
        let options = HttpOptions {
            url: Some("http://127.0.0.1:1/private".into()),
            method: Some("POST".into()),
            body_column: Some("payload".into()),
            require_body: true,
            hide_endpoint: true,
            ..Default::default()
        };
        let mut http = Http::new("notify", options).unwrap();
        http.output_schema(&Schema::new(vec![Field::new("payload", DataType::String)]))
            .unwrap();
        for value in [Value::Null, Value::Text(String::new())] {
            let error = http
                .apply(Row {
                    row: 1,
                    values: vec![value],
                })
                .unwrap_err();
            assert!(error.to_string().contains("body is empty"));
            assert!(!error.to_string().contains("private"));
        }
    }
}
