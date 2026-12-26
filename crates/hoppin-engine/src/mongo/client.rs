//! The MongoDB connection behind the steps.

use std::time::Duration;

use hoppin_core::data::{DataError, Location, Row, Schema, Value};
use mongodb::bson::{Bson, Document, doc, spec::BinarySubtype};
use mongodb::error::{ErrorKind, WriteFailure};
use mongodb::options::{ClientOptions, Credential};
use mongodb::{Client, Collection};
use serde_json::Value as J;
use tokio::runtime::Runtime;

use super::{
    MongoCondition, MongoDeleteOptions, MongoField, MongoInputOptions, MongoOutputOptions,
    MongoTarget, When,
};
use crate::transform::{Outcome, Rows, Transform};

const TIMEOUT: Duration = Duration::from_secs(30);

struct Connection {
    runtime: Runtime,
    collection: Collection<Document>,
}

fn connect(t: &MongoTarget) -> Result<Connection, String> {
    if !(t.url.starts_with("mongodb://") || t.url.starts_with("mongodb+srv://")) {
        return Err("a MongoDB url is written mongodb://host:27017 or mongodb+srv://…".into());
    }
    if t.database.is_empty() || t.collection.is_empty() {
        return Err("`database` and `collection` must not be empty".into());
    }
    crate::tls::install_default_provider();
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .map_err(|e| format!("cannot start: {e}"))?;
    let collection = runtime.block_on(async {
        // The message of a bad address can hold its password.
        let mut o = ClientOptions::parse(&t.url)
            .await
            .map_err(|_| "the MongoDB url cannot be read".to_string())?;
        o.app_name = Some("hoppin".into());
        o.server_selection_timeout = Some(TIMEOUT);
        if !t.user.is_empty() {
            let mut c = Credential::default();
            c.username = Some(t.user.clone());
            c.password = Some(t.password.clone());
            c.source = Some(if t.auth_database.is_empty() {
                "admin".into()
            } else {
                t.auth_database.clone()
            });
            o.credential = Some(c);
        }
        let client = Client::with_options(o).map_err(|e| explain(&e))?;
        Ok::<_, String>(client.database(&t.database).collection(&t.collection))
    })?;
    Ok(Connection {
        runtime,
        collection,
    })
}

/// A driver error as a sentence; the driver's own text is a dump of its
/// internal state.
fn explain(e: &mongodb::error::Error) -> String {
    match e.kind.as_ref() {
        ErrorKind::Authentication { message, .. } => {
            format!("cannot log in ({message}); check `user`, `password` and `auth-database`")
        }
        ErrorKind::ServerSelection { message, .. } => {
            // The last error seen from a server, out of the topology dump.
            let cause = message
                .split_once("Error: Kind: ")
                .and_then(|(_, rest)| rest.split_once(", labels"))
                .map_or("no answer", |(cause, _)| cause);
            format!(
                "no MongoDB server answered within {} s ({cause}); check the url",
                TIMEOUT.as_secs()
            )
        }
        ErrorKind::InsertMany(m) => m
            .write_errors
            .as_ref()
            .and_then(|w| w.first())
            .map_or_else(|| e.to_string(), |w| w.message.clone()),
        ErrorKind::Write(WriteFailure::WriteError(w)) => w.message.clone(),
        ErrorKind::Command(c) => c.message.clone(),
        ErrorKind::Io(io) => io.to_string(),
        _ => {
            let text = e.to_string();
            let text = text.strip_prefix("Kind: ").unwrap_or(&text);
            text.split_once(", labels: ")
                .map_or(text, |(message, _)| message)
                .to_string()
        }
    }
}

/// The shell's looser JSON that MongoDB also takes, as JSON: keys without
/// quotes (`{$or: [...]}`) and single-quoted strings.
fn strict(text: &str) -> String {
    let mut out = String::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' | '\'' => {
                out.push('"');
                while let Some(d) = chars.next() {
                    match d {
                        '\\' => match chars.next() {
                            Some('\'') => out.push('\''),
                            Some(e) => {
                                out.push('\\');
                                out.push(e);
                            }
                            None => out.push('\\'),
                        },
                        d if d == c => break,
                        '"' => out.push_str("\\\""),
                        d => out.push(d),
                    }
                }
                out.push('"');
            }
            c if c.is_alphabetic() || c == '$' || c == '_' => {
                let mut word = String::from(c);
                while let Some(d) =
                    chars.next_if(|d| d.is_alphanumeric() || matches!(d, '$' | '_' | '.'))
                {
                    word.push(d);
                }
                while chars.next_if(|d| d.is_whitespace()).is_some() {}
                if chars.peek() == Some(&':') {
                    out.push('"');
                    out.push_str(&word);
                    out.push('"');
                } else {
                    out.push_str(&word);
                }
            }
            c => out.push(c),
        }
    }
    out
}

/// Extended JSON text (`{"$oid": "…"}` and the like) as a BSON value.
fn from_json(text: &str) -> Result<Bson, String> {
    let json: J = serde_json::from_str(text)
        .or_else(|e| serde_json::from_str(&strict(text)).map_err(|_| e))
        .map_err(|e| format!("not JSON: {e}"))?;
    Bson::try_from(json).map_err(|e| format!("not extended JSON: {e}"))
}

fn document(text: &str, what: &str) -> Result<Document, String> {
    if text.trim().is_empty() {
        return Ok(Document::new());
    }
    match from_json(text).map_err(|e| format!("{what}: {e}"))? {
        Bson::Document(d) => Ok(d),
        _ => Err(format!("{what} must be a JSON object")),
    }
}

/// JSON as Java writes it, so that rows compare with Hop's: `{"a": 1}`.
fn json_text(v: &Bson, out: &mut String) {
    match v {
        Bson::Document(d) => {
            out.push('{');
            for (i, (k, v)) in d.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                out.push_str(&J::from(k.as_str()).to_string());
                out.push_str(": ");
                json_text(v, out);
            }
            out.push('}');
        }
        Bson::Array(a) => {
            out.push('[');
            for (i, v) in a.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                json_text(v, out);
            }
            out.push(']');
        }
        other => out.push_str(&other.clone().into_relaxed_extjson().to_string()),
    }
}

/// A value of a document as a row's text; a missing or null one is empty.
fn text(v: &Bson) -> String {
    match v {
        Bson::Null | Bson::Undefined => String::new(),
        Bson::String(s) => s.clone(),
        Bson::ObjectId(id) => id.to_hex(),
        Bson::Int32(n) => n.to_string(),
        Bson::Int64(n) => n.to_string(),
        Bson::Double(f) => f.to_string(),
        Bson::Boolean(b) => b.to_string(),
        Bson::Decimal128(d) => d.to_string(),
        Bson::DateTime(d) => d.try_to_rfc3339_string().unwrap_or_default(),
        Bson::Binary(b) if b.subtype == BinarySubtype::Uuid && b.bytes.len() == 16 => {
            let h: String = b.bytes.iter().map(|x| format!("{x:02x}")).collect();
            format!(
                "{}-{}-{}-{}-{}",
                &h[..8],
                &h[8..12],
                &h[12..16],
                &h[16..20],
                &h[20..]
            )
        }
        other => {
            let mut out = String::new();
            json_text(other, &mut out);
            out
        }
    }
}

/// A step of a path: a key or an array index.
#[derive(Debug, PartialEq)]
enum Part {
    Key(String),
    Index(usize),
}

/// `a.b[1].c` as its parts; a leading `$.` is the document itself.
fn parts(path: &str) -> Result<Vec<Part>, String> {
    let path = path.strip_prefix("$.").unwrap_or(path);
    let mut out = Vec::new();
    for piece in path.split('.').filter(|p| !p.is_empty()) {
        let mut rest = piece;
        if let Some(at) = rest.find('[') {
            if at > 0 {
                out.push(Part::Key(rest[..at].to_string()));
            }
            rest = &rest[at..];
            while let Some(inner) = rest.strip_prefix('[') {
                let (n, after) = inner
                    .split_once(']')
                    .ok_or_else(|| format!("`{path}` has a `[` without `]`"))?;
                out.push(Part::Index(n.trim().parse().map_err(|_| {
                    format!("`{path}`: only numbered array elements are supported")
                })?));
                rest = after;
            }
        } else {
            out.push(Part::Key(rest.to_string()));
        }
    }
    Ok(out)
}

/// The dot notation MongoDB filters use: `ids[0]` is `ids.0`.
fn dotted(parts: &[Part]) -> String {
    let names: Vec<String> = parts
        .iter()
        .map(|p| match p {
            Part::Key(k) => k.clone(),
            Part::Index(i) => i.to_string(),
        })
        .collect();
    names.join(".")
}

fn lookup<'a>(d: &'a Document, parts: &[Part]) -> Option<&'a Bson> {
    let (Part::Key(first), rest) = parts.split_first()? else {
        return None;
    };
    let mut at = d.get(first)?;
    for part in rest {
        at = match (part, at) {
            (Part::Key(k), Bson::Document(d)) => d.get(k)?,
            (Part::Index(i), Bson::Array(a)) => a.get(*i)?,
            _ => return None,
        };
    }
    Some(at)
}

/// Sets `value` at `parts` below `at`, making the documents and arrays on
/// the way.
fn set(at: &mut Bson, parts: &[Part], value: Bson) -> Result<(), String> {
    let Some((part, rest)) = parts.split_first() else {
        *at = value;
        return Ok(());
    };
    match part {
        Part::Key(k) => {
            if matches!(at, Bson::Null) {
                *at = Bson::Document(Document::new());
            }
            let Bson::Document(d) = at else {
                return Err(format!("`{k}` is inside a value that is not a document"));
            };
            if !d.contains_key(k) {
                d.insert(k.clone(), Bson::Null);
            }
            set(d.get_mut(k).ok_or("missing key")?, rest, value)
        }
        Part::Index(i) => {
            if matches!(at, Bson::Null) {
                *at = Bson::Array(Vec::new());
            }
            let Bson::Array(a) = at else {
                return Err(format!("[{i}] is inside a value that is not an array"));
            };
            if a.len() <= *i {
                a.resize(*i + 1, Bson::Null);
            }
            set(&mut a[*i], rest, value)
        }
    }
}

/// A row's value as MongoDB stores it; `None` for an empty one.
fn stored(v: &Value, json: bool) -> Result<Option<Bson>, String> {
    Ok(Some(match v {
        Value::Null => return Ok(None),
        Value::Text(s) if json => from_json(s)?,
        Value::Text(s) => Bson::String(s.clone()),
        Value::Int(n) => Bson::Int64(*n),
        Value::Float(f) => Bson::Double(*f),
        Value::Bool(b) => Bson::Boolean(*b),
        // Hop keeps exact numbers as text.
        Value::Decimal(_) => Bson::String(v.to_string()),
        other => {
            let s = other.to_string();
            chrono::DateTime::parse_from_rfc3339(&s)
                .map(|d| d.naive_utc())
                .ok()
                .or_else(|| chrono::NaiveDateTime::parse_from_str(&s, "%Y-%m-%d %H:%M:%S%.f").ok())
                .or_else(|| {
                    chrono::NaiveDate::parse_from_str(&s, "%Y-%m-%d")
                        .ok()?
                        .and_hms_opt(0, 0, 0)
                })
                .map(|d| {
                    Bson::DateTime(mongodb::bson::DateTime::from_millis(
                        d.and_utc().timestamp_millis(),
                    ))
                })
                .unwrap_or(Bson::String(s))
        }
    }))
}

/// The documents of a `mongodb-input` query, one row of text per document.
pub fn read(o: &MongoInputOptions) -> Result<Vec<Vec<String>>, String> {
    let paths = o
        .columns
        .iter()
        .map(|(_, p)| parts(p))
        .collect::<Result<Vec<_>, _>>()?;
    let stages = if o.pipeline {
        let Bson::Array(a) = from_json(&format!("[{}]", o.query.trim().trim_matches(['[', ']'])))
            .map_err(|e| format!("query: {e}"))?
        else {
            return Err("a pipeline is a list of stages".into());
        };
        a.into_iter()
            .map(|s| match s {
                Bson::Document(d) => Ok(d),
                _ => Err("each stage of a pipeline is a JSON object".to_string()),
            })
            .collect::<Result<Vec<_>, _>>()?
    } else {
        Vec::new()
    };
    let filter = if o.pipeline {
        Document::new()
    } else {
        document(&o.query, "query")?
    };
    let projection = document(&o.projection, "projection")?;
    let c = connect(&o.target)?;
    c.runtime.block_on(async {
        let fail = |e: mongodb::error::Error| format!("query failed: {}", explain(&e));
        let mut cursor = if o.pipeline {
            c.collection
                .aggregate(stages)
                .await
                .map_err(fail)?
                .with_type()
        } else {
            let mut find = c.collection.find(filter);
            if !projection.is_empty() {
                find = find.projection(projection);
            }
            find.await.map_err(fail)?
        };
        let mut rows = Vec::new();
        while cursor.advance().await.map_err(fail)? {
            let d: Document = cursor.deserialize_current().map_err(fail)?;
            let mut row: Vec<String> = paths
                .iter()
                .map(|p| lookup(&d, p).map(text).unwrap_or_default())
                .collect();
            if !o.document.is_empty() {
                let mut json = String::new();
                json_text(&Bson::Document(d), &mut json);
                row.push(json);
            }
            rows.push(row);
        }
        Ok(rows)
    })
}

fn column(input: &Schema, name: &str) -> Result<usize, String> {
    input
        .index_of(name)
        .ok_or_else(|| crate::suggest::unknown_column(name, input))
}

fn error(step: &str, ty: &str, row: Option<u64>, m: String) -> DataError {
    let loc = match row {
        Some(r) => Location::default().with_row(r),
        None => Location::default(),
    };
    DataError::new(loc, format!("step `{step}` ({ty}): {m}"))
}

pub struct MongoOutput {
    step: String,
    o: MongoOutputOptions,
    connection: Option<Connection>,
    /// Column and path of each field.
    fields: Vec<(usize, Vec<Part>)>,
    batch: Vec<Document>,
    /// The row of each document in `batch`, to name the one refused.
    batch_rows: Vec<u64>,
}

impl MongoOutput {
    pub fn new(step: &str, o: MongoOutputOptions) -> MongoOutput {
        MongoOutput {
            step: step.to_string(),
            o,
            connection: None,
            fields: Vec::new(),
            batch: Vec::new(),
            batch_rows: Vec::new(),
        }
    }

    fn err(&self, row: Option<u64>, m: String) -> DataError {
        error(&self.step, "mongodb-output", row, m)
    }

    /// The fields that pass `keep` with their row values.
    fn values<'a>(
        &'a self,
        row: &'a Row,
        keep: impl Fn(&MongoField) -> bool + 'a,
    ) -> impl Iterator<Item = Result<(&'a MongoField, &'a [Part], Option<Bson>), String>> + 'a {
        self.o
            .fields
            .iter()
            .zip(&self.fields)
            .filter(move |(f, _)| keep(f))
            .map(|(f, (i, path))| {
                let v = stored(&row.values[*i], f.json)
                    .map_err(|e| format!("column `{}`: {e}", f.column))?;
                Ok((
                    f,
                    path.as_slice(),
                    v.or_else(|| f.null.then_some(Bson::Null)),
                ))
            })
    }

    /// The whole document a row makes; `None` when every value is empty.
    fn build(&self, row: &Row) -> Result<Option<Document>, String> {
        let mut root = Bson::Document(Document::new());
        let mut any = false;
        for item in self.values(row, |_| true) {
            let (_, path, value) = item?;
            if let Some(value) = value {
                set(&mut root, path, value)?;
                any = true;
            }
        }
        match root {
            Bson::Document(d) if any => Ok(Some(d)),
            Bson::Document(_) => Ok(None),
            _ => Err("a row's document is a JSON object".into()),
        }
    }

    fn filter(&self, row: &Row) -> Result<Option<Document>, String> {
        let mut filter = Document::new();
        for item in self.values(row, |f| f.matching) {
            let (f, path, value) = item?;
            let Some(value) = value else { continue };
            if path.is_empty() && f.json {
                return match value {
                    Bson::Document(d) => Ok(Some(d)),
                    _ => Err("the filter in a column must be a JSON object".into()),
                };
            }
            filter.insert(dotted(path), value);
        }
        Ok((!filter.is_empty()).then_some(filter))
    }

    fn update(&self, row: &Row) -> Result<(), String> {
        let c = self.connection.as_ref().ok_or("not connected")?;
        // A row without a value to find a document by changes nothing.
        let Some(filter) = self.filter(row)? else {
            return Ok(());
        };
        let fail = |e: mongodb::error::Error| format!("write failed: {}", explain(&e));
        if self.o.fields.iter().all(|f| f.operator.is_empty()) {
            let Some(new) = self.build(row)? else {
                return Ok(());
            };
            c.runtime
                .block_on(async {
                    c.collection
                        .replace_one(filter, new)
                        .upsert(self.o.upsert)
                        .await
                })
                .map_err(fail)?;
            return Ok(());
        }
        let conditional = self
            .o
            .fields
            .iter()
            .any(|f| !f.matching && f.when != When::Always);
        let exists = conditional
            && c.runtime
                .block_on(async { c.collection.find_one(filter.clone()).await })
                .map_err(fail)?
                .is_some();
        let mut change = Document::new();
        for item in self.values(row, |f| !f.matching && !f.operator.is_empty()) {
            let (f, path, value) = item?;
            if (conditional && exists && f.when == When::Insert)
                || (conditional && !exists && f.when == When::Update)
            {
                continue;
            }
            let Some(value) = value else { continue };
            let key: Vec<&str> = path
                .iter()
                .filter_map(|p| match p {
                    Part::Key(k) => Some(k.as_str()),
                    Part::Index(_) => None,
                })
                .collect();
            if !change.contains_key(&f.operator) {
                change.insert(f.operator.clone(), doc! {});
            }
            change
                .get_document_mut(&f.operator)
                .map_err(|e| e.to_string())?
                .insert(key.join("."), value);
        }
        if change.is_empty() {
            return Ok(());
        }
        c.runtime
            .block_on(async {
                if self.o.multi {
                    c.collection
                        .update_many(filter, change)
                        .upsert(self.o.upsert)
                        .await
                } else {
                    c.collection
                        .update_one(filter, change)
                        .upsert(self.o.upsert)
                        .await
                }
            })
            .map_err(fail)?;
        Ok(())
    }

    /// Writes the collected documents. An error names the row the server
    /// refused; the documents before it are written.
    fn flush(&mut self) -> Result<(), DataError> {
        if self.batch.is_empty() {
            return Ok(());
        }
        let documents = std::mem::take(&mut self.batch);
        let rows = std::mem::take(&mut self.batch_rows);
        let c = self
            .connection
            .as_ref()
            .ok_or_else(|| self.err(None, "not connected".into()))?;
        c.runtime
            .block_on(async { c.collection.insert_many(documents).await })
            .map_err(|e| {
                let refused = match e.kind.as_ref() {
                    ErrorKind::InsertMany(m) => m
                        .write_errors
                        .as_ref()
                        .and_then(|w| w.first())
                        .and_then(|w| rows.get(w.index).copied()),
                    _ => None,
                };
                self.err(
                    refused.or_else(|| rows.last().copied()),
                    format!("write failed: {}", explain(&e)),
                )
            })?;
        Ok(())
    }
}

impl Transform for MongoOutput {
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        self.fields.clear();
        for f in &self.o.fields {
            let i = column(input, &f.column).map_err(|e| self.err(None, e))?;
            let path = parts(&f.path).map_err(|e| self.err(None, e))?;
            if !f.operator.is_empty() && path.iter().any(|p| matches!(p, Part::Index(_))) {
                return Err(self.err(
                    None,
                    format!("`{}`: an operator cannot change one array element", f.path),
                ));
            }
            self.fields.push((i, path));
        }
        if self.o.update && !self.o.fields.iter().any(|f| f.matching) {
            return Err(self.err(None, "an update needs a field to match on".into()));
        }
        let c = connect(&self.o.target).map_err(|e| self.err(None, e))?;
        if self.o.truncate {
            c.runtime
                .block_on(async { c.collection.delete_many(doc! {}).await })
                .map_err(|e| {
                    self.err(
                        None,
                        format!("cannot empty the collection: {}", explain(&e)),
                    )
                })?;
        }
        self.connection = Some(c);
        Ok(input.clone())
    }

    fn apply(&mut self, row: Row) -> Result<Outcome, DataError> {
        if self.o.update {
            self.update(&row).map_err(|e| self.err(Some(row.row), e))?;
        } else {
            if let Some(d) = self.build(&row).map_err(|e| self.err(Some(row.row), e))? {
                self.batch.push(d);
                self.batch_rows.push(row.row);
            }
            if self.batch.len() >= self.o.batch_size.max(1) {
                self.flush()?;
            }
        }
        Ok(Outcome::Keep(row))
    }

    fn finish(&mut self) -> Result<Rows<'_>, DataError> {
        self.flush()?;
        Ok(Box::new(std::iter::empty()))
    }
}

pub struct MongoDelete {
    step: String,
    o: MongoDeleteOptions,
    connection: Option<Connection>,
    columns: Vec<(usize, usize)>,
}

impl MongoDelete {
    pub fn new(step: &str, o: MongoDeleteOptions) -> MongoDelete {
        MongoDelete {
            step: step.to_string(),
            o,
            connection: None,
            columns: Vec::new(),
        }
    }

    fn err(&self, row: Option<u64>, m: String) -> DataError {
        error(&self.step, "mongodb-delete", row, m)
    }

    /// The filter of one row; `None` when a condition has no value, so that
    /// an empty field never widens what is removed.
    fn filter(&self, row: &Row) -> Result<Option<Document>, String> {
        if self.o.conditions.is_empty() {
            return document(&self.o.query, "query").map(Some);
        }
        let mut all = Vec::new();
        for (
            MongoCondition {
                path,
                operator,
                json,
                ..
            },
            (a, b),
        ) in self.o.conditions.iter().zip(&self.columns)
        {
            let value = |i: usize| stored(&row.values[i], *json);
            let test = match operator.as_str() {
                "is null" => doc! { "$exists": false },
                "is not null" => doc! { "$exists": true },
                "between" => {
                    let (Some(low), Some(high)) = (value(*a)?, value(*b)?) else {
                        return Ok(None);
                    };
                    doc! { "$gt": low, "$lt": high }
                }
                other => {
                    let Some(v) = value(*a)? else {
                        return Ok(None);
                    };
                    let op = match other {
                        "=" => "$eq",
                        "<>" => "$ne",
                        "<" => "$lt",
                        "<=" => "$lte",
                        ">" => "$gt",
                        ">=" => "$gte",
                        _ => return Err(format!("unknown operator `{other}`")),
                    };
                    doc! { op: v }
                }
            };
            all.push(doc! { dotted(&parts(path)?): test });
        }
        Ok(Some(doc! { "$and": all }))
    }
}

impl Transform for MongoDelete {
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        self.columns.clear();
        for c in &self.o.conditions {
            let unused = c.operator == "is null" || c.operator == "is not null";
            let a = if unused {
                0
            } else {
                column(input, &c.column).map_err(|e| self.err(None, e))?
            };
            let b = if c.operator == "between" {
                column(input, &c.column2).map_err(|e| self.err(None, e))?
            } else {
                0
            };
            self.columns.push((a, b));
        }
        if self.o.conditions.is_empty() && self.o.query.trim().is_empty() {
            return Err(self.err(None, "no condition or query says what to remove".into()));
        }
        self.connection = Some(connect(&self.o.target).map_err(|e| self.err(None, e))?);
        Ok(input.clone())
    }

    fn apply(&mut self, row: Row) -> Result<Outcome, DataError> {
        let filter = self.filter(&row).map_err(|e| self.err(Some(row.row), e))?;
        if let (Some(filter), Some(c)) = (filter, self.connection.as_ref()) {
            c.runtime
                .block_on(async { c.collection.delete_many(filter).await })
                .map_err(|e| self.err(Some(row.row), format!("delete failed: {}", explain(&e))))?;
        }
        Ok(Outcome::Keep(row))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_build_documents_and_arrays() {
        let mut root = Bson::Document(Document::new());
        for (path, v) in [("ids[1]", "b"), ("ids[0]", "a"), ("x.y", "c")] {
            set(&mut root, &parts(path).unwrap(), Bson::String(v.into())).unwrap();
        }
        let mut out = String::new();
        json_text(&root, &mut out);
        assert_eq!(out, r#"{"ids": ["a", "b"], "x": {"y": "c"}}"#);
        let Bson::Document(d) = root else { panic!() };
        assert_eq!(text(lookup(&d, &parts("$.ids[1]").unwrap()).unwrap()), "b");
        assert!(lookup(&d, &parts("x.z").unwrap()).is_none());
    }

    #[test]
    fn extended_json_is_read() {
        let d = document(r#"{"_id": {"$oid": "0123456789abcdef01234567"}}"#, "q").unwrap();
        assert!(matches!(d.get("_id"), Some(Bson::ObjectId(_))));
        let loose = document(r#"{$or: [{name: 'a "b"'}, {"n": true}]}"#, "q").unwrap();
        assert_eq!(loose.get_array("$or").unwrap().len(), 2);
    }
}
