//! Trino (and Presto's successors using its protocol): read a table or a
//! query, which reaches Hive, Iceberg and Delta Lake tables among others.
//!
//! The url is `trino://user@host:8080/catalog/schema`, or `trinos://` for
//! TLS, which a password needs; the password may be in
//! `HOPPIN_TRINO_PASSWORD` instead.

use std::collections::VecDeque;
use std::io::BufReader;
use std::time::Duration;

use base64::Engine;
use hoppin_core::data::{
    DataError, DataType, Field, Item, Location, RecordSource, Row, Schema, Value,
};
use serde_json::Value as Json;

use crate::http_service::{ServiceUrl, USER_AGENT, agent, basic, text_of};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrinoOptions {
    pub url: String,
    pub query: Option<String>,
    pub table: Option<String>,
}

const EXAMPLE: &str = "trino://user@host:8080/catalog/schema (trinos:// for TLS)";

#[derive(Debug, Clone)]
struct Server {
    base: String,
    user: String,
    authorization: Option<String>,
    catalog: Option<String>,
    schema: Option<String>,
}

fn server(url: &str) -> Result<Server, String> {
    let bad = || format!("the Trino url must look like {EXAMPLE}");
    let u = ServiceUrl::parse(url).ok_or_else(bad)?;
    let (http, port) = match u.scheme.as_str() {
        "trino" => ("http", 8080),
        "trinos" => ("https", 443),
        _ => return Err(bad()),
    };
    let mut parts = u.path.split('/').filter(|p| !p.is_empty());
    let catalog = parts.next().map(str::to_string);
    let schema = parts.next().map(str::to_string);
    if parts.next().is_some() {
        return Err(bad());
    }
    let has_port = match u.host.rfind(']') {
        Some(end) => u.host[end..].contains(':'),
        None => u.host.contains(':'),
    };
    let base = if has_port {
        format!("{http}://{}", u.host)
    } else {
        format!("{http}://{}:{port}", u.host)
    };
    let user = u.user.unwrap_or_else(|| "hoppin".into());
    let password = u.password.or_else(|| {
        std::env::var("HOPPIN_TRINO_PASSWORD")
            .ok()
            .filter(|p| !p.is_empty())
    });
    let authorization = match password {
        Some(_) if http == "http" => {
            return Err("Trino takes a password over TLS only; use trinos://".into());
        }
        Some(p) => Some(basic(&user, &p)),
        None => None,
    };
    Ok(Server {
        base,
        user,
        authorization,
        catalog,
        schema,
    })
}

/// Whether the url is well formed (`${...}` is filled in at run time).
pub(crate) fn check_url(url: &str) -> Result<(), String> {
    if url.contains("${") {
        return Ok(());
    }
    server(url).map(|_| ())
}

impl Server {
    fn headers<B>(&self, mut r: ureq::RequestBuilder<B>) -> ureq::RequestBuilder<B> {
        r = r
            .header("User-Agent", USER_AGENT)
            .header("X-Trino-User", &self.user)
            .header("X-Trino-Source", "hoppin")
            // Times with all their digits, not only milliseconds.
            .header("X-Trino-Client-Capabilities", "PARAMETRIC_DATETIME");
        if let Some(a) = &self.authorization {
            r = r.header("Authorization", a);
        }
        if let Some(c) = &self.catalog {
            r = r.header("X-Trino-Catalog", c);
        }
        if let Some(s) = &self.schema {
            r = r.header("X-Trino-Schema", s);
        }
        r
    }

    /// One page of an answer: `sql` starts the query, else `uri` reads on.
    fn page(&self, sql: Option<&str>, uri: &str) -> Result<Json, String> {
        let cannot = |e: ureq::Error| format!("cannot reach Trino at {}: {e}", self.base);
        let mut tries = 0;
        loop {
            let response = match sql {
                Some(sql) => self.headers(agent().post(uri)).send(sql).map_err(cannot)?,
                None => self.headers(agent().get(uri)).call().map_err(cannot)?,
            };
            let status = response.status().as_u16();
            let mut body = response.into_body().into_reader();
            match status {
                200 => {
                    let answer: Json = serde_json::from_reader(BufReader::new(body))
                        .map_err(|e| format!("the answer from Trino is not readable: {e}"))?;
                    if let Some(message) = answer["error"]["message"].as_str() {
                        return Err(format!("Trino: {message}"));
                    }
                    return Ok(answer);
                }
                // Busy: ask again, as the protocol says.
                429 | 502..=504 if tries < 20 => {
                    tries += 1;
                    std::thread::sleep(Duration::from_millis(100 * tries));
                }
                401 | 403 => {
                    return Err(format!(
                        "Trino refused the user or password: {}",
                        text_of(&mut body)
                    ));
                }
                _ => return Err(format!("Trino error ({status}): {}", text_of(&mut body))),
            }
        }
    }

    /// The next page's address, which must be on the same server: the
    /// request carries the sign-in.
    fn next(&self, answer: &Json) -> Result<Option<String>, String> {
        let Some(uri) = answer["nextUri"].as_str() else {
            return Ok(None);
        };
        if !uri
            .strip_prefix(&self.base)
            .is_some_and(|rest| rest.starts_with('/'))
        {
            return Err(format!(
                "Trino answered with an address that is not {}: {uri}; use that address in the url",
                self.base
            ));
        }
        Ok(Some(uri.to_string()))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Bool,
    Int,
    Float,
    Decimal(u8, u8),
    Date,
    Timestamp,
    Bytes,
    /// Text as it comes; other types as JSON text.
    Text,
}

fn kind(declared: &str) -> Kind {
    let (name, arguments) = declared.split_once('(').unwrap_or((declared, ""));
    match name {
        "boolean" => Kind::Bool,
        "tinyint" | "smallint" | "integer" | "bigint" => Kind::Int,
        "real" | "double" => Kind::Float,
        "decimal" => {
            let mut n = arguments
                .trim_end_matches(')')
                .split(',')
                .map(|a| a.trim().parse().unwrap_or(0));
            let precision = n.next().unwrap_or(38);
            Kind::Decimal(precision, n.next().unwrap_or(0))
        }
        "date" => Kind::Date,
        // A time zone has no place in a timestamp column: kept as text.
        "timestamp" if !declared.contains("with time zone") => Kind::Timestamp,
        "varbinary" => Kind::Bytes,
        _ => Kind::Text,
    }
}

fn data_type(k: Kind) -> DataType {
    match k {
        Kind::Bool => DataType::Boolean,
        Kind::Int => DataType::Integer,
        Kind::Float => DataType::Float,
        Kind::Decimal(precision, scale) => DataType::Decimal { precision, scale },
        Kind::Date => DataType::Date,
        Kind::Timestamp => DataType::Timestamp,
        Kind::Bytes | Kind::Text => DataType::String,
    }
}

fn decode(k: Kind, v: Json) -> Result<Value, String> {
    let text = match v {
        Json::Null => return Ok(Value::Null),
        Json::String(s) => s,
        v => v.to_string(),
    };
    let bad = |what: &str| format!("{text:?} is not {what}");
    Ok(match k {
        Kind::Bool => Value::Bool(text == "true"),
        Kind::Int => Value::Int(text.parse().map_err(|_| bad("a whole number"))?),
        Kind::Float => Value::Float(text.parse().map_err(|_| bad("a number"))?),
        Kind::Decimal(..) => Value::decimal(&text).ok_or_else(|| bad("a decimal"))?,
        Kind::Date => {
            Value::Date(hoppin_core::date::parse_date(&text).ok_or_else(|| bad("a date"))?)
        }
        Kind::Timestamp => Value::Timestamp(
            hoppin_core::date::parse_timestamp(&text).ok_or_else(|| {
                bad("a date and time with at most 9 digits after the second")
            })?,
        ),
        Kind::Bytes => Value::Text(
            base64::engine::general_purpose::STANDARD
                .decode(&text)
                .map_err(|_| bad("base64"))?
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect(),
        ),
        Kind::Text => Value::Text(text),
    })
}

pub(crate) struct Source {
    server: Server,
    columns: Vec<(String, Kind)>,
    schema: Schema,
    rows: VecDeque<Json>,
    next: Option<String>,
    row: u64,
}

impl Source {
    pub(crate) fn open(o: &TrinoOptions) -> Result<Source, String> {
        let server = server(&o.url)?;
        let sql = match (&o.query, &o.table) {
            (Some(q), _) => q.trim().trim_end_matches(';').to_string(),
            (None, Some(t)) => format!(
                "SELECT * FROM {}",
                t.split('.')
                    .map(|p| format!("\"{}\"", p.replace('"', "\"\"")))
                    .collect::<Vec<_>>()
                    .join(".")
            ),
            (None, None) => return Err("`query` or `table` is missing".into()),
        };
        let first = server.page(Some(&sql), &format!("{}/v1/statement", server.base))?;
        let mut source = Source {
            server,
            columns: Vec::new(),
            schema: Schema::new(Vec::new()),
            rows: VecDeque::new(),
            next: None,
            row: 0,
        };
        source.take(first)?;
        // The columns arrive with the first results.
        while source.columns.is_empty() {
            let Some(uri) = source.next.take() else {
                return Err("the query gave no columns; it must be a SELECT".into());
            };
            let answer = source.server.page(None, &uri)?;
            source.take(answer)?;
        }
        source.schema = Schema::new(
            source
                .columns
                .iter()
                .map(|(n, k)| Field::new(n.clone(), data_type(*k)))
                .collect(),
        );
        Ok(source)
    }

    fn take(&mut self, mut answer: Json) -> Result<(), String> {
        self.next = self.server.next(&answer)?;
        if self.columns.is_empty()
            && let Some(columns) = answer["columns"].as_array()
        {
            self.columns = columns
                .iter()
                .map(|c| {
                    (
                        c["name"].as_str().unwrap_or_default().to_string(),
                        kind(c["type"].as_str().unwrap_or_default()),
                    )
                })
                .collect();
        }
        if let Json::Array(rows) = answer["data"].take() {
            self.rows.extend(rows);
        }
        Ok(())
    }
}

impl RecordSource for Source {
    fn schema(&self) -> &Schema {
        &self.schema
    }

    fn next_item(&mut self) -> Result<Option<Item>, DataError> {
        let row = self.row + 1;
        let err = |m: String| DataError::new(Location::default(), format!("row {row}: {m}"));
        while self.rows.is_empty() {
            let Some(uri) = self.next.take() else {
                return Ok(None);
            };
            let answer = self.server.page(None, &uri).map_err(err)?;
            self.take(answer).map_err(err)?;
        }
        let Some(Json::Array(items)) = self.rows.pop_front() else {
            return Err(err("a row is not a list".into()));
        };
        if items.len() != self.columns.len() {
            return Err(err(format!(
                "{} values for {} columns",
                items.len(),
                self.columns.len()
            )));
        }
        let values = self
            .columns
            .iter()
            .zip(items)
            .map(|((n, k), v)| decode(*k, v).map_err(|e| format!("column `{n}`: {e}")))
            .collect::<Result<_, _>>()
            .map_err(err)?;
        self.row = row;
        Ok(Some(Item::Row(Row { row, values })))
    }

    fn name(&self) -> String {
        "Trino".into()
    }
}

impl Drop for Source {
    /// Stops a query that was not read to its end.
    fn drop(&mut self) {
        if let Some(uri) = &self.next {
            let _ = self.server.headers(agent().delete(uri)).call();
        }
    }
}
