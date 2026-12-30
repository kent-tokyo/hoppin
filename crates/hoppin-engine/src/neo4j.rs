//! Cypher on a graph database: the `neo4j-cypher` step (Apache Hop's Neo4j
//! Cypher) and the `cypher` workflow action.
//!
//! The address is `neo4j+http://user:password@host:7474/database` (or
//! `neo4j+https://`; the database is `neo4j` when left out). Requests go to
//! the Query API (`/db/{database}/query/v2`, Neo4j 5.19 and later); a
//! server without it gets the older HTTP transaction API. Values travel as
//! request parameters, never inside the statement text.
//!
//! Other addresses: `bolt://` (or `bolt+s://`; Memgraph, or Neo4j),
//! `falkordb://host:6379/graph` (or `falkordbs://`) and
//! `age://user:password@host:5432/database/graph` (Apache AGE).

mod age;
mod bolt;
mod falkor;
mod wire;

use std::time::Duration;

use base64::Engine as _;
use hoppin_core::data::{DataError, DataType, Field, Location, Row, Schema, Value};
use serde_json::{Map, Value as J, json};

use crate::transform::{Outcome, Rows, Transform};

/// Attempts after an error the server marks as transient (the transaction
/// is rolled back, so running it again is safe).
const RETRIES: u32 = 3;

/// Schemes of the addresses that are not HTTP.
const OTHER: [&str; 5] = [
    "bolt://",
    "bolt+s://",
    "falkordb://",
    "falkordbs://",
    "age://",
];

/// Whether `url` is a graph database address.
pub fn is_url(url: &str) -> bool {
    url.starts_with("neo4j+http://")
        || url.starts_with("neo4j+https://")
        || OTHER.iter().any(|s| url.starts_with(s))
}

/// Which API the server speaks, found on the first request.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Api {
    Unknown,
    Query,
    Legacy,
}

pub struct Client(Server);

enum Server {
    Http(Box<Http>),
    Bolt(bolt::Bolt),
    Falkor(falkor::Falkor),
    Age(Box<age::Age>),
}

struct Http {
    agent: ureq::Agent,
    /// `http://host:7474/db/{database}`.
    base: String,
    /// The address without the login, for messages.
    shown: String,
    auth: Option<String>,
    api: Api,
}

/// The column names and rows of one statement.
#[derive(Debug, Default, PartialEq)]
pub struct Records {
    pub fields: Vec<String>,
    pub rows: Vec<Vec<J>>,
}

/// An error, and whether running the statement again is safe.
struct Failure {
    message: String,
    transient: bool,
}

impl Failure {
    fn new(message: String) -> Failure {
        Failure {
            message,
            transient: false,
        }
    }
}

impl Client {
    pub fn new(url: &str) -> Result<Client, String> {
        let bolt = [("bolt://", false), ("bolt+s://", true)];
        for (scheme, tls) in bolt {
            if let Some(rest) = url.strip_prefix(scheme) {
                let address = wire::Address::parse(rest, 7687)?;
                return Ok(Client(Server::Bolt(bolt::Bolt::open(&address, tls)?)));
            }
        }
        for (scheme, tls) in [("falkordb://", false), ("falkordbs://", true)] {
            if let Some(rest) = url.strip_prefix(scheme) {
                let address = wire::Address::parse(rest, 6379)?;
                return Ok(Client(Server::Falkor(falkor::Falkor::open(&address, tls)?)));
            }
        }
        if let Some(rest) = url.strip_prefix("age://") {
            return Ok(Client(Server::Age(Box::new(age::Age::open(rest)?))));
        }
        Ok(Client(Server::Http(Box::new(Http::new(url)?))))
    }

    /// Runs the statements, each with its parameters; in one transaction
    /// where the server has one. `returns` names the columns to read, which
    /// Apache AGE must know before.
    pub fn run_returning(
        &mut self,
        statements: &[(&str, &J)],
        returns: &[String],
    ) -> Result<Vec<Records>, String> {
        match &mut self.0 {
            Server::Http(c) => c.run(statements),
            Server::Bolt(c) => c.run(statements),
            Server::Falkor(c) => c.run(statements),
            Server::Age(c) => c.run(statements, returns),
        }
    }

    pub fn run(&mut self, statements: &[(&str, &J)]) -> Result<Vec<Records>, String> {
        self.run_returning(statements, &[])
    }
}

impl Http {
    fn new(url: &str) -> Result<Http, String> {
        let (scheme, rest) = if let Some(r) = url.strip_prefix("neo4j+http://") {
            ("http", r)
        } else if let Some(r) = url.strip_prefix("neo4j+https://") {
            ("https", r)
        } else {
            return Err(
                "a Neo4j url is written neo4j+http://user:password@host:7474/database \
                 (or neo4j+https://)"
                    .into(),
            );
        };
        // The password may hold `/` or `@`; a host and a database cannot
        // hold `@`.
        let (login, rest) = match rest.rsplit_once('@') {
            Some((login, rest)) => (Some(login), rest),
            None => (None, rest),
        };
        let (host, database) = rest.split_once('/').unwrap_or((rest, ""));
        let database = database.trim_end_matches('/');
        let database = if database.is_empty() {
            "neo4j"
        } else {
            database
        };
        if host.is_empty() || database.contains(['/', '?', '#']) {
            return Err("the Neo4j url needs a host, and at most a database after it".into());
        }
        let auth = login.map(|l| {
            let (user, password) = l.split_once(':').unwrap_or((l, ""));
            let login = format!("{user}:{password}");
            format!(
                "Basic {}",
                base64::engine::general_purpose::STANDARD.encode(login)
            )
        });
        let agent: ureq::Agent = crate::redirect::manual(ureq::Agent::config_builder())
            .timeout_global(Some(Duration::from_secs(600)))
            .http_status_as_error(false)
            .build()
            .into();
        Ok(Http {
            agent,
            base: format!("{scheme}://{host}/db/{database}"),
            shown: format!("{scheme}://{host}/{database}"),
            auth,
            api: Api::Unknown,
        })
    }

    fn post(&self, url: &str, body: &J) -> Result<(u16, J), Failure> {
        let mut request = self
            .agent
            .post(url)
            .header("Accept", "application/json")
            .header("Content-Type", "application/json");
        if let Some(a) = &self.auth {
            request = request.header("Authorization", a);
        }
        let mut response = request.send(body.to_string()).map_err(|e| {
            Failure::new(format!(
                "{} could not be reached ({})",
                self.shown,
                match e {
                    ureq::Error::Timeout(_) => "timed out".to_string(),
                    ureq::Error::HostNotFound => "host not found".to_string(),
                    ureq::Error::Io(e) => e.kind().to_string(),
                    other => other.to_string(),
                }
            ))
        })?;
        let status = response.status().as_u16();
        let text = response
            .body_mut()
            .with_config()
            .limit(256 * 1024 * 1024)
            .read_to_string()
            .map_err(|e| Failure::new(format!("{}: cannot read the answer: {e}", self.shown)))?;
        let value = serde_json::from_str(&text).unwrap_or(J::Null);
        Ok((status, value))
    }

    /// The first error of an answer, or of its status.
    fn check(&self, status: u16, body: &J) -> Result<(), Failure> {
        if status == 401 || status == 403 {
            return Err(Failure::new(format!(
                "{} refused the login (HTTP {status}); check the user and password",
                self.shown
            )));
        }
        if let Some(e) = body["errors"].as_array().and_then(|a| a.first()) {
            let code = e["code"].as_str().unwrap_or("");
            return Err(Failure {
                message: format!("{code}: {}", e["message"].as_str().unwrap_or("")),
                transient: code.starts_with("Neo.TransientError."),
            });
        }
        if !(200..300).contains(&status) {
            return Err(Failure::new(format!(
                "{} answered HTTP {status}; is this the HTTP port (7474), not Bolt (7687)?",
                self.shown
            )));
        }
        Ok(())
    }

    fn once(&mut self, statements: &[(&str, &J)]) -> Result<Vec<Records>, Failure> {
        if self.api != Api::Legacy {
            match self.query_api(statements)? {
                Some(r) => {
                    self.api = Api::Query;
                    return Ok(r);
                }
                None => self.api = Api::Legacy,
            }
        }
        self.legacy(statements)
    }

    /// `None` when the server has no Query API.
    fn query_api(&self, statements: &[(&str, &J)]) -> Result<Option<Vec<Records>>, Failure> {
        let body = |s: &str, p: &J| json!({"statement": s, "parameters": p});
        let url = format!("{}/query/v2", self.base);
        let records = |b: &J| Records {
            fields: strings(&b["data"]["fields"]),
            rows: arrays(&b["data"]["values"]),
        };
        let missing = |status: u16, b: &J| {
            self.api == Api::Unknown && status == 404 && b["errors"].as_array().is_none()
        };
        if let [(s, p)] = statements {
            let (status, b) = self.post(&url, &body(s, p))?;
            if missing(status, &b) {
                return Ok(None);
            }
            self.check(status, &b)?;
            return Ok(Some(vec![records(&b)]));
        }
        // Several statements: one explicit transaction.
        let mut tx: Option<String> = None;
        let mut out = Vec::new();
        for (s, p) in statements {
            let at = match &tx {
                Some(id) => format!("{url}/tx/{id}"),
                None => format!("{url}/tx"),
            };
            let (status, b) = self.post(&at, &body(s, p))?;
            if tx.is_none() && missing(status, &b) {
                return Ok(None);
            }
            self.check(status, &b)?;
            if tx.is_none() {
                tx = b["transaction"]["id"].as_str().map(str::to_string);
                if tx.is_none() {
                    return Err(Failure::new(format!(
                        "{}: the answer names no transaction",
                        self.shown
                    )));
                }
            }
            out.push(records(&b));
        }
        if let Some(id) = tx {
            let (status, b) = self.post(&format!("{url}/tx/{id}/commit"), &json!({}))?;
            self.check(status, &b)?;
        }
        Ok(Some(out))
    }

    /// The HTTP API of Neo4j 4: all statements in one transaction.
    fn legacy(&self, statements: &[(&str, &J)]) -> Result<Vec<Records>, Failure> {
        let list: Vec<J> = statements
            .iter()
            .map(|(s, p)| json!({"statement": s, "parameters": p}))
            .collect();
        let (status, b) = self.post(
            &format!("{}/tx/commit", self.base),
            &json!({ "statements": list }),
        )?;
        self.check(status, &b)?;
        Ok(b["results"]
            .as_array()
            .map(|a| {
                a.iter()
                    .map(|r| Records {
                        fields: strings(&r["columns"]),
                        rows: r["data"]
                            .as_array()
                            .map(|d| {
                                d.iter()
                                    .filter_map(|x| x["row"].as_array().cloned())
                                    .collect()
                            })
                            .unwrap_or_default(),
                    })
                    .collect()
            })
            .unwrap_or_default())
    }

    /// Runs the statements, each with its parameters, in one transaction.
    fn run(&mut self, statements: &[(&str, &J)]) -> Result<Vec<Records>, String> {
        let mut attempt = 0;
        loop {
            match self.once(statements) {
                Ok(r) => return Ok(r),
                Err(e) if e.transient && attempt < RETRIES => {
                    attempt += 1;
                    std::thread::sleep(Duration::from_millis(200 << attempt));
                }
                Err(e) => return Err(e.message),
            }
        }
    }
}

fn strings(v: &J) -> Vec<String> {
    v.as_array()
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

fn arrays(v: &J) -> Vec<Vec<J>> {
    v.as_array()
        .map(|a| a.iter().filter_map(|x| x.as_array().cloned()).collect())
        .unwrap_or_default()
}

/// The statements of a script, split as Hop's Neo4j Cypher script does: at
/// a `;` that starts a line.
pub fn split_script(script: &str) -> Vec<&str> {
    script
        .split("\n;")
        .map(|s| s.trim().trim_end_matches(';').trim_end())
        .filter(|s| !s.is_empty())
        .collect()
}

/// Runs a script in one transaction and returns how many statements ran.
pub fn run_script(url: &str, script: &str) -> Result<usize, String> {
    let statements = split_script(script);
    if statements.is_empty() {
        return Err("the script holds no statement".into());
    }
    let none = json!({});
    let list: Vec<(&str, &J)> = statements.iter().map(|s| (*s, &none)).collect();
    Client::new(url)?.run(&list)?;
    Ok(statements.len())
}

/// Settings of a `neo4j-cypher` step.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CypherOptions {
    pub url: String,
    pub query: String,
    /// The statement is this column's text in each row.
    pub query_column: Option<String>,
    /// Parameter name and the column that fills it.
    pub params: Vec<(String, String)>,
    /// Parameter name and `string`, `integer`, `number`, `boolean`, `list`
    /// (text split at commas, or `list:;` at `;`) or `vector` (numbers),
    /// where the column's own type is not the one to send.
    pub param_types: Vec<(String, String)>,
    /// Columns the statement returns, with their types.
    pub returns: Vec<(String, String)>,
    /// Send `batch-size` rows as one list parameter of this name.
    pub unwind: Option<String>,
    pub batch_size: usize,
    /// With `unwind`: the rows go on unchanged, as with Hop's Neo4j Output.
    pub keep_input: bool,
    /// A row the statement returns nothing for stays, with the returned
    /// columns empty.
    pub keep_unmatched: bool,
    /// Name and column: each `` `{{name}}` `` in the statement becomes the
    /// column's text, quoted as a label or relationship type.
    pub name_columns: Vec<(String, String)>,
}

/// `name` as a column type of `returns` / `param-types`.
pub fn value_type(name: &str) -> Option<DataType> {
    Some(match name {
        "string" => DataType::String,
        "integer" => DataType::Integer,
        "number" => DataType::Float,
        "boolean" => DataType::Boolean,
        _ => return None,
    })
}

/// How a parameter is sent.
#[derive(Debug, Clone, PartialEq)]
enum Send {
    As(Option<DataType>),
    /// Text split at the separator.
    List(String),
    Vector,
}

/// `name` as an entry of `param-types`.
pub(crate) fn is_param_type(name: &str) -> bool {
    send_as(name).is_some()
}

fn send_as(name: &str) -> Option<Send> {
    Some(match name {
        "list" => Send::List(",".into()),
        "vector" => Send::Vector,
        _ => match name.strip_prefix("list:") {
            Some(separator) if !separator.is_empty() => Send::List(separator.into()),
            _ => Send::As(Some(value_type(name)?)),
        },
    })
}

/// The parts of a list written as text; numbers are sent as numbers, as Hop
/// does.
fn list(text: &str, separator: &str) -> Vec<J> {
    text.split(separator)
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .map(|p| match p.parse::<f64>() {
            Ok(n) if n.is_finite() => J::from(n),
            _ => J::String(p.to_string()),
        })
        .collect()
}

fn send(v: &Value, how: &Send) -> Result<J, String> {
    if matches!(v, Value::Null) {
        return Ok(J::Null);
    }
    match how {
        Send::As(ty) => parameter(v, *ty),
        Send::List(separator) => Ok(J::Array(list(&v.to_string(), separator))),
        Send::Vector => {
            let text = v.to_string();
            let inner = text.trim();
            let inner = inner
                .strip_prefix('[')
                .and_then(|t| t.strip_suffix(']'))
                .unwrap_or(inner);
            let numbers = list(inner, ",");
            if numbers.iter().any(|n| !n.is_number()) {
                return Err(format!("`{v}` is not a list of numbers"));
            }
            Ok(J::Array(numbers))
        }
    }
}

fn parameter(v: &Value, ty: Option<DataType>) -> Result<J, String> {
    if matches!(v, Value::Null) {
        return Ok(J::Null);
    }
    let text = || v.to_string();
    let bad = |what: &str| format!("`{v}` is not {what}");
    Ok(match ty {
        Some(DataType::String) => J::String(text()),
        Some(DataType::Integer) => text()
            .trim()
            .parse::<i64>()
            .map(J::from)
            .map_err(|_| bad("an integer"))?,
        Some(DataType::Float) => text()
            .trim()
            .parse::<f64>()
            .ok()
            .filter(|f| f.is_finite())
            .map(J::from)
            .ok_or_else(|| bad("a number"))?,
        Some(DataType::Boolean) => match text().to_ascii_lowercase().as_str() {
            "true" | "y" | "yes" | "1" => J::Bool(true),
            "false" | "n" | "no" | "0" => J::Bool(false),
            _ => return Err(bad("a boolean")),
        },
        _ => match v {
            Value::Int(n) => J::from(*n),
            // Neo4j has no decimal type: its numbers are 64-bit floats.
            Value::Float(_) | Value::Decimal(_) => {
                return parameter(v, Some(DataType::Float));
            }
            Value::Bool(b) => J::Bool(*b),
            _ => J::String(text()),
        },
    })
}

fn returned(v: &J, ty: DataType) -> Result<Value, String> {
    let bad = || format!("the value {v} is not of the column's type");
    Ok(match (v, ty) {
        (J::Null, _) => Value::Null,
        (J::String(s), DataType::String) => Value::Text(s.clone()),
        (other, DataType::String) => Value::Text(other.to_string()),
        (J::Number(n), DataType::Integer) => Value::Int(n.as_i64().ok_or_else(bad)?),
        (J::Number(n), DataType::Float) => Value::Float(n.as_f64().ok_or_else(bad)?),
        (J::Bool(b), DataType::Boolean) => Value::Bool(*b),
        (J::String(s), DataType::Integer) => Value::Int(s.parse().map_err(|_| bad())?),
        (J::String(s), DataType::Float) => Value::Float(s.parse().map_err(|_| bad())?),
        // FalkorDB and Apache AGE send booleans as text.
        (J::String(s), DataType::Boolean) if s == "true" || s == "false" => {
            Value::Bool(s == "true")
        }
        _ => return Err(bad()),
    })
}

pub struct Cypher {
    step: String,
    o: CypherOptions,
    client: Option<Client>,
    /// Column and type of each parameter.
    inputs: Vec<(usize, Send)>,
    /// Placeholder and column of each of `name_columns`.
    names: Vec<(String, usize)>,
    /// The statement the collected rows belong to.
    statement: String,
    qi: Option<usize>,
    types: Vec<DataType>,
    /// Rows of the list being collected (`unwind`).
    batch: Vec<J>,
    last_row: u64,
}

impl Cypher {
    pub fn new(step: &str, o: CypherOptions) -> Cypher {
        Cypher {
            step: step.to_string(),
            o,
            client: None,
            inputs: Vec::new(),
            names: Vec::new(),
            statement: String::new(),
            qi: None,
            types: Vec::new(),
            batch: Vec::new(),
            last_row: 0,
        }
    }

    fn err(&self, row: Option<u64>, m: String) -> DataError {
        let loc = match row {
            Some(r) => Location::default().with_row(r),
            None => Location::default(),
        };
        DataError::new(loc, format!("step `{}` (neo4j-cypher): {m}", self.step))
    }

    fn execute(&mut self, statement: &str, parameters: &J) -> Result<Records, String> {
        let returns: Vec<String> = self.o.returns.iter().map(|(n, _)| n.clone()).collect();
        let client = self.client.as_mut().ok_or("not connected")?;
        Ok(client
            .run_returning(&[(statement, parameters)], &returns)?
            .pop()
            .unwrap_or_default())
    }

    /// The returned columns of each record.
    fn values(&self, records: &Records) -> Result<Vec<Vec<Value>>, String> {
        if self.o.returns.is_empty() {
            return Ok(Vec::new());
        }
        let at = self
            .o
            .returns
            .iter()
            .map(|(name, _)| {
                records
                    .fields
                    .iter()
                    .position(|f| f == name)
                    .ok_or_else(|| {
                        format!(
                            "the statement returns no `{name}` (it returns: {})",
                            records.fields.join(", ")
                        )
                    })
            })
            .collect::<Result<Vec<_>, _>>()?;
        records
            .rows
            .iter()
            .map(|r| {
                at.iter()
                    .zip(&self.types)
                    .map(|(&i, &ty)| returned(r.get(i).unwrap_or(&J::Null), ty))
                    .collect()
            })
            .collect()
    }

    fn flush(&mut self) -> Result<Vec<Row>, DataError> {
        if self.batch.is_empty() {
            return Ok(Vec::new());
        }
        let name = self.o.unwind.clone().unwrap_or_default();
        let mut parameters = Map::new();
        parameters.insert(name, J::Array(std::mem::take(&mut self.batch)));
        let statement = self.statement.clone();
        let row = self.last_row;
        let records = self
            .execute(&statement, &J::Object(parameters))
            .map_err(|e| self.err(Some(row), e))?;
        Ok(self
            .values(&records)
            .map_err(|e| self.err(Some(row), e))?
            .into_iter()
            .map(|values| Row { row, values })
            .collect())
    }
}

impl Transform for Cypher {
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        let column = |name: &str| {
            input
                .index_of(name)
                .ok_or_else(|| crate::suggest::unknown_column(name, input))
        };
        self.inputs.clear();
        for (param, name) in &self.o.params {
            let i = column(name).map_err(|e| self.err(None, format!("params: {e}")))?;
            let ty = match self.o.param_types.iter().find(|(p, _)| p == param) {
                Some((_, t)) => send_as(t)
                    .ok_or_else(|| self.err(None, format!("param-types: `{t}` is not a type")))?,
                None => Send::As(None),
            };
            self.inputs.push((i, ty));
        }
        self.names.clear();
        for (name, c) in &self.o.name_columns {
            let i = column(c).map_err(|e| self.err(None, format!("name-columns: {e}")))?;
            self.names.push((format!("`{{{{{name}}}}}`"), i));
        }
        if let Some(c) = &self.o.query_column {
            self.qi = Some(column(c).map_err(|e| self.err(None, format!("query-column: {e}")))?);
        }
        // Rows collected into a list have no single row to carry on.
        let mut fields = if self.o.unwind.is_some() && !self.o.keep_input {
            Vec::new()
        } else {
            input.fields.clone()
        };
        self.types.clear();
        for (name, ty) in &self.o.returns {
            let ty = value_type(ty)
                .ok_or_else(|| self.err(None, format!("returns: `{ty}` is not a type")))?;
            if fields.iter().any(|f| &f.name == name) {
                return Err(self.err(
                    None,
                    format!(
                        "the rows already have a column `{name}`; return it under another name"
                    ),
                ));
            }
            self.types.push(ty);
            fields.push(Field::new(name, ty));
        }
        self.client = Some(Client::new(&self.o.url).map_err(|e| self.err(None, e))?);
        Ok(Schema::new(fields))
    }

    fn apply(&mut self, row: Row) -> Result<Outcome, DataError> {
        let mut parameters = Map::new();
        for ((name, _), (i, ty)) in self.o.params.iter().zip(&self.inputs) {
            let v = send(&row.values[*i], ty)
                .map_err(|e| self.err(Some(row.row), format!("parameter `{name}`: {e}")))?;
            parameters.insert(name.clone(), v);
        }
        let mut statement = match self.qi {
            Some(i) => row.values[i].to_string(),
            None => self.o.query.clone(),
        };
        for (placeholder, i) in &self.names {
            let name = match &row.values[*i] {
                Value::Null => String::new(),
                v => v.to_string(),
            };
            if name.is_empty() {
                return Err(self.err(
                    Some(row.row),
                    "the column that names a label or relationship is empty".into(),
                ));
            }
            statement = statement.replace(placeholder, &format!("`{}`", name.replace('`', "``")));
        }
        if self.o.unwind.is_some() {
            // One statement names one set of labels.
            let mut returned = Vec::new();
            if statement != self.statement {
                returned = self.flush()?;
                self.statement = statement;
            }
            self.last_row = row.row;
            self.batch.push(J::Object(parameters));
            if self.batch.len() >= self.o.batch_size.max(1) {
                returned.extend(self.flush()?);
            }
            return Ok(if self.o.keep_input {
                Outcome::Keep(row)
            } else {
                Outcome::Many(returned)
            });
        }
        // An empty vector finds nothing; the database is not asked.
        let no_vector = self.o.keep_unmatched
            && self.inputs.iter().any(|(i, how)| {
                *how == Send::Vector
                    && match &row.values[*i] {
                        Value::Null => true,
                        v => v.to_string().trim_matches(['[', ']', ' ']).is_empty(),
                    }
            });
        let records = if no_vector {
            Records::default()
        } else {
            self.execute(&statement, &J::Object(parameters))
                .map_err(|e| self.err(Some(row.row), e))?
        };
        if self.o.returns.is_empty() {
            return Ok(Outcome::Keep(row));
        }
        let mut found = if no_vector {
            Vec::new()
        } else {
            self.values(&records)
                .map_err(|e| self.err(Some(row.row), e))?
        };
        if found.is_empty() && self.o.keep_unmatched {
            found.push(vec![Value::Null; self.types.len()]);
        }
        let rows = found
            .into_iter()
            .map(|values| {
                let mut out = row.clone();
                out.values.extend(values);
                out
            })
            .collect();
        Ok(Outcome::Many(rows))
    }

    fn finish(&mut self) -> Result<Rows<'_>, DataError> {
        Ok(Box::new(self.flush()?.into_iter().map(Ok)))
    }
}

#[cfg(test)]
#[path = "../tests/unit/neo4j_tests.rs"]
mod tests;
