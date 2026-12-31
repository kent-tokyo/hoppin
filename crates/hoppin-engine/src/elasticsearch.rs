//! Elasticsearch and OpenSearch: read an index, or index rows into one.
//!
//! The columns of an input are `_id` and the top-level fields of the index's
//! mapping. Numbers keep the digits they were indexed with (the whole
//! document is fetched even when only some columns are read). A search that
//! failed on any shard or timed out stops the run, so a part of an index is
//! never taken for all of it.
//!
//! The url is `http://user:password@host:9200` or `https://...`; the password
//! may be in `HOPPIN_ELASTICSEARCH_PASSWORD` instead, or an API key in
//! `HOPPIN_ELASTICSEARCH_API_KEY`.

use std::collections::VecDeque;
use std::fs::File;
use std::io::{BufRead, BufReader, BufWriter, Read, Seek, Write};

use hoppin_core::data::{
    DataError, DataType, Field, Item, Location, RecordSource, Row, Schema, Value,
};
use serde_json::{Map, Value as Json, json};

use crate::http_service::{ServiceUrl, USER_AGENT, agent, basic, text_of};
use crate::transform::Commit;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ElasticOptions {
    pub url: String,
    pub index: String,
    /// Input: a query of the search API as JSON (default: every document).
    pub query: Option<String>,
    /// Input: the columns to read (empty: `_id` and every mapped field).
    pub columns: Vec<String>,
    /// Output: the column that gives each document's id.
    pub id_column: Option<String>,
}

/// Documents per search page.
const PAGE: usize = 1000;
/// The size of one bulk request.
const BULK: usize = 5 * 1024 * 1024;
const EXAMPLE: &str = "http://user:password@host:9200 (or https://)";

#[derive(Debug, Clone)]
struct Server {
    base: String,
    authorization: Option<String>,
}

fn env(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.is_empty())
}

fn server(url: &str) -> Result<Server, String> {
    let bad = || format!("the Elasticsearch url must look like {EXAMPLE}");
    let u = ServiceUrl::parse(url).ok_or_else(bad)?;
    if !matches!(u.scheme.as_str(), "http" | "https") {
        return Err(bad());
    }
    let path = if u.path.is_empty() {
        String::new()
    } else {
        format!("/{}", u.path)
    };
    let authorization = match (&u.user, env("HOPPIN_ELASTICSEARCH_API_KEY")) {
        (Some(user), _) => Some(basic(
            user,
            &u.password
                .or_else(|| env("HOPPIN_ELASTICSEARCH_PASSWORD"))
                .unwrap_or_default(),
        )),
        (None, Some(key)) => Some(format!("ApiKey {key}")),
        (None, None) => None,
    };
    Ok(Server {
        base: format!("{}://{}{path}", u.scheme, u.host),
        authorization,
    })
}

/// Whether the url and the index name are well formed (`${...}` is filled in
/// at run time).
pub(crate) fn check(url: &str, index: &str) -> Result<(), String> {
    if !url.contains("${") {
        server(url)?;
    }
    if !index.contains("${")
        && (index.is_empty() || index.contains(['/', '\\', '?', '#', ' ', '"', '%']))
    {
        return Err(format!("`{index}` is not an index name"));
    }
    Ok(())
}

/// A path segment percent-encoded, keeping what index names and patterns use.
fn segment(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'*' | b',' => {
                char::from(b).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

enum Method {
    Get,
    Post(Vec<u8>, &'static str),
    Delete(Vec<u8>),
}

impl Server {
    /// The status and the body of one request.
    fn call(&self, path: &str, method: Method) -> Result<(u16, Box<dyn Read>), String> {
        let url = format!("{}{path}", self.base);
        let authorization = self.authorization.as_deref().unwrap_or_default();
        let cannot = |e: ureq::Error| format!("cannot reach Elasticsearch at {}: {e}", self.base);
        let a = agent();
        let response = match method {
            Method::Get => {
                let mut r = a.get(&url).header("User-Agent", USER_AGENT);
                if !authorization.is_empty() {
                    r = r.header("Authorization", authorization);
                }
                r.call().map_err(cannot)?
            }
            Method::Post(body, kind) => {
                let mut r = a
                    .post(&url)
                    .header("User-Agent", USER_AGENT)
                    .header("Content-Type", kind);
                if !authorization.is_empty() {
                    r = r.header("Authorization", authorization);
                }
                r.send(&body[..]).map_err(cannot)?
            }
            Method::Delete(body) => {
                let mut r = a
                    .delete(&url)
                    .header("User-Agent", USER_AGENT)
                    .header("Content-Type", "application/json")
                    .force_send_body();
                if !authorization.is_empty() {
                    r = r.header("Authorization", authorization);
                }
                r.send(&body[..]).map_err(cannot)?
            }
        };
        let status = response.status().as_u16();
        Ok((status, Box::new(response.into_body().into_reader())))
    }

    /// The JSON answer of a request that must succeed.
    fn json(&self, path: &str, method: Method, index: &str) -> Result<Json, String> {
        let (status, mut body) = self.call(path, method)?;
        if status != 200 {
            let text = text_of(&mut body);
            return Err(match status {
                401 | 403 => format!("Elasticsearch refused the user or password: {text}"),
                404 if text.contains("index_not_found") => {
                    format!("there is no index `{index}` at {}", self.base)
                }
                301..=308 => format!(
                    "{} answered with a redirect ({status}); use the address it points to",
                    self.base
                ),
                _ => format!("Elasticsearch error ({status}): {text}"),
            });
        }
        serde_json::from_reader(BufReader::new(body))
            .map_err(|e| format!("the answer from Elasticsearch is not readable: {e}"))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Bool,
    Int,
    UnsignedLong,
    Float,
    /// `scaled_float`: read as the exact number written.
    Scaled,
    Text,
}

fn kind(declared: &str) -> Kind {
    match declared {
        "boolean" => Kind::Bool,
        "byte" | "short" | "integer" | "long" => Kind::Int,
        "unsigned_long" => Kind::UnsignedLong,
        "half_float" | "float" | "double" => Kind::Float,
        "scaled_float" => Kind::Scaled,
        _ => Kind::Text,
    }
}

fn data_type(k: Kind) -> DataType {
    match k {
        Kind::Bool => DataType::Boolean,
        Kind::Int => DataType::Integer,
        Kind::UnsignedLong => DataType::Decimal {
            precision: 20,
            scale: 0,
        },
        Kind::Float => DataType::Float,
        Kind::Scaled => DataType::Decimal {
            precision: 38,
            scale: 0,
        },
        Kind::Text => DataType::String,
    }
}

fn decode(k: Kind, v: Json) -> Result<Value, String> {
    let v = match v {
        Json::Array(mut items) if k != Kind::Text => match items.len() {
            0 => return Ok(Value::Null),
            1 => items.remove(0),
            _ => {
                return Err(
                    "the document holds several values here; leave the column out with `columns`"
                        .into(),
                );
            }
        },
        v => v,
    };
    let text = match v {
        Json::Null => return Ok(Value::Null),
        Json::String(s) => s,
        v => v.to_string(),
    };
    let bad = |what: &str| format!("{text:?} is not {what}");
    Ok(match k {
        Kind::Bool => match text.as_str() {
            "true" => Value::Bool(true),
            "false" | "" => Value::Bool(false),
            _ => return Err(bad("true or false")),
        },
        Kind::Int => Value::Int(text.parse().map_err(|_| bad("a whole number"))?),
        Kind::UnsignedLong | Kind::Scaled => {
            Value::decimal(&text).ok_or_else(|| bad("a decimal number"))?
        }
        Kind::Float => Value::Float(text.parse().map_err(|_| bad("a number"))?),
        Kind::Text => Value::Text(text),
    })
}

pub(crate) struct Source {
    server: Server,
    index: String,
    /// `None` for `_id`.
    columns: Vec<(Option<String>, Kind)>,
    /// Fields of the mapping: a document must hold no other when every
    /// column is read.
    mapped: Option<Vec<String>>,
    schema: Schema,
    scroll: Option<String>,
    hits: VecDeque<Json>,
    done: bool,
    row: u64,
}

impl Source {
    pub(crate) fn open(o: &ElasticOptions) -> Result<Source, String> {
        let server = server(&o.url)?;
        let index = segment(&o.index);
        let mapping = server.json(&format!("/{index}/_mapping"), Method::Get, &o.index)?;
        let mut fields: Vec<(String, Kind)> = Vec::new();
        for of_index in mapping.as_object().into_iter().flat_map(Map::values) {
            let properties = of_index["mappings"]["properties"].as_object();
            for (name, field) in properties.into_iter().flatten() {
                let k = kind(field["type"].as_str().unwrap_or("object"));
                match fields.iter_mut().find(|(n, _)| n == name) {
                    Some((_, was)) if *was != k => *was = Kind::Text,
                    Some(_) => {}
                    None => fields.push((name.clone(), k)),
                }
            }
        }
        let all: Vec<(Option<String>, Kind)> = std::iter::once((None, Kind::Text))
            .chain(fields.iter().map(|(n, k)| (Some(n.clone()), *k)))
            .collect();
        let name = |c: &Option<String>| c.clone().unwrap_or_else(|| "_id".into());
        let columns = if o.columns.is_empty() {
            all
        } else {
            o.columns
                .iter()
                .map(|wanted| {
                    all.iter()
                        .find(|(c, _)| name(c) == *wanted)
                        .cloned()
                        .ok_or_else(|| {
                            let names: Vec<String> = all.iter().map(|(c, _)| name(c)).collect();
                            format!(
                                "index {} has no field `{wanted}`{}; its fields are: {}",
                                o.index,
                                crate::suggest::closest(wanted, names.iter().map(String::as_str))
                                    .map(|s| format!(" (did you mean `{s}`?)"))
                                    .unwrap_or_default(),
                                names.join(", ")
                            )
                        })
                })
                .collect::<Result<_, _>>()?
        };
        let mut search = json!({"size": PAGE, "sort": ["_doc"]});
        if let Some(q) = &o.query {
            search["query"] =
                serde_json::from_str(q).map_err(|e| format!("`query` is not JSON: {e}"))?;
        }
        // Fields are picked here: the server writes a filtered _source anew,
        // which can change the digits of a number.
        if columns.iter().all(|(c, _)| c.is_none()) {
            search["_source"] = json!(false);
        }
        let schema = Schema::new(
            columns
                .iter()
                .map(|(c, k)| Field::new(name(c), data_type(*k)))
                .collect(),
        );
        let mut source = Source {
            server,
            index: o.index.clone(),
            columns,
            mapped: o
                .columns
                .is_empty()
                .then(|| fields.into_iter().map(|(n, _)| n).collect()),
            schema,
            scroll: None,
            hits: VecDeque::new(),
            done: false,
            row: 0,
        };
        source.page(
            &format!("/{index}/_search?scroll=10m"),
            search.to_string().into_bytes(),
        )?;
        Ok(source)
    }

    fn page(&mut self, path: &str, body: Vec<u8>) -> Result<(), String> {
        let mut answer =
            self.server
                .json(path, Method::Post(body, "application/json"), &self.index)?;
        if answer["timed_out"].as_bool() != Some(false) {
            return Err("the search timed out, so its result is not complete".into());
        }
        if answer["_shards"]["failed"].as_u64() != Some(0) {
            return Err(format!(
                "the search failed on some shards, so its result is not complete: {}",
                answer["_shards"]["failures"]
            ));
        }
        if let Some(id) = answer["_scroll_id"].as_str() {
            self.scroll = Some(id.to_string());
        }
        let Json::Array(hits) = answer["hits"]["hits"].take() else {
            return Err("the answer from Elasticsearch has no hits".into());
        };
        self.done = hits.is_empty();
        self.hits = hits.into();
        Ok(())
    }

    fn values(&self, mut hit: Json) -> Result<Vec<Value>, String> {
        let id = hit["_id"].as_str().map(str::to_string);
        let wants_source = self.columns.iter().any(|(c, _)| c.is_some());
        let mut source = match hit["_source"].take() {
            Json::Object(o) => o,
            _ if wants_source => {
                return Err(
                    "the document has no _source (the index may not keep it), so its fields cannot be read"
                        .into(),
                );
            }
            _ => Map::new(),
        };
        if let Some(mapped) = &self.mapped
            && let Some(other) = source.keys().find(|k| !mapped.contains(k))
        {
            return Err(format!(
                "the document has a field `{other}` that the mapping does not; say which fields to read with `columns`"
            ));
        }
        self.columns
            .iter()
            .map(|(c, k)| match c {
                None => Ok(id.clone().map_or(Value::Null, Value::Text)),
                Some(name) => decode(*k, source.remove(name).unwrap_or(Json::Null))
                    .map_err(|e| format!("column `{name}`: {e}")),
            })
            .collect()
    }
}

impl RecordSource for Source {
    fn schema(&self) -> &Schema {
        &self.schema
    }

    fn next_item(&mut self) -> Result<Option<Item>, DataError> {
        let row = self.row + 1;
        let err = |m: String| DataError::new(Location::default(), format!("row {row}: {m}"));
        if self.hits.is_empty() && !self.done {
            let Some(id) = &self.scroll else {
                return Err(err("Elasticsearch gave no way to read on".into()));
            };
            let body = json!({"scroll": "10m", "scroll_id": id});
            self.page("/_search/scroll", body.to_string().into_bytes())
                .map_err(err)?;
        }
        let Some(hit) = self.hits.pop_front() else {
            return Ok(None);
        };
        let values = self.values(hit).map_err(err)?;
        self.row = row;
        Ok(Some(Item::Row(Row { row, values })))
    }

    fn name(&self) -> String {
        "Elasticsearch".into()
    }
}

impl Drop for Source {
    /// Frees the server's scroll; it would expire by itself anyway.
    fn drop(&mut self) {
        if let Some(id) = &self.scroll {
            let body = json!({"scroll_id": id}).to_string().into_bytes();
            let _ = self.server.call("/_search/scroll", Method::Delete(body));
        }
    }
}

/// A value as JSON, keeping every digit.
fn encode(v: &Value) -> Result<Json, String> {
    Ok(match v {
        Value::Null => Json::Null,
        Value::Bool(b) => json!(b),
        Value::Int(i) => json!(i),
        Value::Float(x) => serde_json::Number::from_f64(*x)
            .map(Json::Number)
            .ok_or_else(|| format!("{x} has no JSON form"))?,
        Value::Decimal(s) => Json::Number(
            s.parse()
                .map_err(|_| format!("{s:?} is not a JSON number"))?,
        ),
        Value::Text(s) => Json::String(s.clone()),
        Value::Date(d) => Json::String(d.to_string()),
        Value::Timestamp(t) => Json::String(t.to_string().replacen(' ', "T", 1)),
    })
}

/// Whether a field of the mapping holds objects or lists, not one value: the
/// input reads these as JSON text, which is turned back into JSON.
fn structured(field: &Json) -> bool {
    match field["type"].as_str() {
        None => field["properties"].is_object(),
        Some(t) => {
            t.ends_with("_range")
                || matches!(
                    t,
                    "object"
                        | "nested"
                        | "flattened"
                        | "flat_object"
                        | "geo_point"
                        | "geo_shape"
                        | "xy_point"
                        | "xy_shape"
                        | "join"
                        | "dense_vector"
                        | "knn_vector"
                        | "sparse_vector"
                        | "rank_features"
                        | "percolator"
                )
        }
    }
}

/// Keeps the rows until the run succeeds, then indexes them.
pub(crate) struct Output {
    step: String,
    options: ElasticOptions,
    fields: Vec<String>,
    /// Which fields take JSON objects or lists, such as `geo_point`.
    structured: Vec<bool>,
    id: Option<usize>,
    server: Option<Server>,
    spool: Option<BufWriter<File>>,
    rows: u64,
}

impl Output {
    pub(crate) fn new(step: &str, options: ElasticOptions) -> Output {
        Output {
            step: step.to_string(),
            options,
            fields: Vec::new(),
            structured: Vec::new(),
            id: None,
            server: None,
            spool: None,
            rows: 0,
        }
    }

    fn error(&self, row: u64, m: impl std::fmt::Display) -> DataError {
        let at = if row > 0 {
            format!("row {row}: ")
        } else {
            String::new()
        };
        DataError::new(
            Location::default(),
            format!("step `{}`: {at}{m}", self.step),
        )
    }

    fn open(&mut self, input: &Schema) -> Result<(), String> {
        let server = server(&self.options.url)?;
        let index = &self.options.index;
        // A mistyped name must not make a new index.
        let mapping = server.json(&format!("/{}/_mapping", segment(index)), Method::Get, index)?;
        self.fields = input.fields.iter().map(|f| f.name.clone()).collect();
        self.structured = self
            .fields
            .iter()
            .map(|name| {
                mapping
                    .as_object()
                    .into_iter()
                    .flat_map(Map::values)
                    .any(|of_index| structured(&of_index["mappings"]["properties"][name]))
            })
            .collect();
        let wanted = self.options.id_column.as_deref();
        self.id = self
            .fields
            .iter()
            .position(|f| f == wanted.unwrap_or("_id"));
        if let (Some(w), None) = (wanted, self.id) {
            return Err(format!(
                "`id-column`: the rows have no column `{w}`; they have: {}",
                self.fields.join(", ")
            ));
        }
        self.server = Some(server);
        self.spool =
            Some(BufWriter::new(tempfile::tempfile().map_err(|e| {
                format!("cannot create a temporary file: {e}")
            })?));
        Ok(())
    }

    /// Two lines of the bulk request: the action and the document.
    fn keep(&mut self, row: &Row) -> Result<(), String> {
        let mut action = json!({"_index": self.options.index});
        if let Some(i) = self.id {
            let id = row.values[i].to_string();
            if id.is_empty() {
                return Err(format!("column `{}`: the id is empty", self.fields[i]));
            }
            action["_id"] = json!(id);
        }
        let mut document = Map::new();
        for ((name, v), structured) in self.fields.iter().zip(&row.values).zip(&self.structured) {
            if name != "_id" {
                let parsed = match v {
                    Value::Text(s) if *structured && s.starts_with(['{', '[']) => {
                        serde_json::from_str(s).ok()
                    }
                    _ => None,
                };
                let json = match parsed {
                    Some(json) => json,
                    None => encode(v).map_err(|e| format!("column `{name}`: {e}"))?,
                };
                document.insert(name.clone(), json);
            }
        }
        let spool = self.spool.as_mut().ok_or("the index was not opened")?;
        writeln!(
            spool,
            "{}\n{}",
            json!({"index": action}),
            Json::Object(document)
        )
        .map_err(|e| format!("cannot write the temporary file: {e}"))?;
        self.rows += 1;
        Ok(())
    }

    pub(crate) fn begin(&mut self, input: &Schema) -> Result<(), DataError> {
        self.open(input).map_err(|e| self.error(0, e))
    }

    pub(crate) fn write(&mut self, row: &Row) -> Result<(), DataError> {
        self.keep(row).map_err(|e| self.error(row.row, e))
    }

    pub(crate) fn pending(&mut self) -> Option<Box<dyn Commit + Send>> {
        let server = self.server.take()?;
        let spool = self.spool.take()?;
        (self.rows > 0).then(|| {
            Box::new(Bulk {
                step: self.step.clone(),
                index: self.options.index.clone(),
                by_id: self.id.is_some(),
                server,
                spool,
                rows: self.rows,
            }) as Box<dyn Commit + Send>
        })
    }
}

struct Bulk {
    step: String,
    index: String,
    by_id: bool,
    server: Server,
    spool: BufWriter<File>,
    rows: u64,
}

impl Bulk {
    /// Sends one request and counts the documents it indexed.
    fn send(&self, body: Vec<u8>, indexed: &mut u64) -> Result<(), String> {
        let answer = self.server.json(
            "/_bulk",
            Method::Post(body, "application/x-ndjson"),
            &self.index,
        )?;
        let items = answer["items"]
            .as_array()
            .ok_or("the answer from Elasticsearch has no items")?;
        let mut first = None;
        for item in items {
            let result = &item["index"];
            if result["error"].is_null() {
                *indexed += 1;
            } else if first.is_none() {
                first = Some(format!(
                    "{}: {}",
                    result["error"]["type"].as_str().unwrap_or("error"),
                    result["error"]["reason"].as_str().unwrap_or_default()
                ));
            }
        }
        match first {
            Some(e) => Err(format!("a document was refused ({e})")),
            None => Ok(()),
        }
    }
}

impl Commit for Bulk {
    fn commit(self: Box<Self>) -> Result<(), String> {
        let mut this = *self;
        let mut indexed = 0;
        let result = (|| {
            this.spool
                .flush()
                .map_err(|e| format!("cannot write the temporary file: {e}"))?;
            let mut file = this.spool.get_ref();
            file.rewind()
                .map_err(|e| format!("cannot read the temporary file: {e}"))?;
            let mut lines = BufReader::new(file);
            let mut body = Vec::new();
            loop {
                let before = body.len();
                for _ in 0..2 {
                    lines
                        .read_until(b'\n', &mut body)
                        .map_err(|e| format!("cannot read the temporary file: {e}"))?;
                }
                let end = body.len() == before;
                if body.len() >= BULK || (end && !body.is_empty()) {
                    this.send(std::mem::take(&mut body), &mut indexed)?;
                }
                if end {
                    return Ok(());
                }
            }
        })();
        result.map_err(|e: String| {
            format!(
                "step `{}`: {e}. {indexed} of {} rows are in the index {}; {}",
                this.step,
                this.rows,
                this.index,
                if this.by_id {
                    "running again writes them by their ids, without duplicates"
                } else {
                    "running again would add them a second time (`id-column` avoids that)"
                }
            )
        })
    }
}
