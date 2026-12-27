//! ClickHouse over its HTTP interface.
//!
//! `clickhouse-output` only appends. ClickHouse has no transactions, so the
//! rows are kept in a temporary file and sent in one request after the whole
//! run has succeeded: a run that fails sends nothing. Values are converted by
//! the table's column types first, because ClickHouse cuts decimals, clamps
//! dates and drops unknown columns without saying so.

use std::fs::File;
use std::io::{BufRead, BufReader, BufWriter, Read, Seek, Write};
use std::time::Duration;

use hoppin_core::data::{
    DataError, DataType, Field, Item, Location, RecordSource, Row, Schema, Value,
};
use hoppin_core::sql::{ColumnType, coerce};

use crate::transform::Commit;

/// Settings of a `clickhouse-input` or `clickhouse-output` step.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ClickHouseOptions {
    /// `clickhouse://user:password@host:8123/database` (`clickhouses://`
    /// for TLS).
    pub url: String,
    /// Input: `SELECT ...`; or
    pub query: Option<String>,
    /// a table (`database.table`). The target table of an output.
    pub table: Option<String>,
}

#[derive(Debug, Clone)]
struct Server {
    base: String,
    database: Option<String>,
    user: Option<String>,
    password: Option<String>,
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = |c: u8| (c as char).to_digit(16);
        if b[i] == b'%'
            && i + 2 < b.len()
            && let (Some(h), Some(l)) = (hex(b[i + 1]), hex(b[i + 2]))
        {
            out.push((h * 16 + l) as u8);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Whether the statement's first word is one that only reads. (The HTTP
/// interface takes one statement per request.)
pub(crate) fn reads_only(sql: &str) -> bool {
    let mut rest = sql;
    loop {
        rest = rest.trim_start_matches(|c: char| c.is_whitespace() || c == '(');
        if let Some(r) = rest.strip_prefix("--") {
            rest = r.split_once('\n').map_or("", |x| x.1);
        } else if let Some(r) = rest.strip_prefix("/*") {
            rest = r.split_once("*/").map_or("", |x| x.1);
        } else {
            break;
        }
    }
    let word: String = rest
        .chars()
        .take_while(char::is_ascii_alphabetic)
        .collect::<String>()
        .to_ascii_lowercase();
    [
        "select", "with", "show", "describe", "desc", "explain", "exists",
    ]
    .contains(&word.as_str())
}

/// Checks the form of the URL, without ever repeating it (it holds the
/// password).
fn server(url: &str) -> Result<Server, String> {
    const EXAMPLE: &str = "clickhouse://user:password@host:8123/database (clickhouses:// for TLS)";
    let (scheme, rest) = url
        .split_once("://")
        .ok_or_else(|| format!("the ClickHouse url must look like {EXAMPLE}"))?;
    let (http, port) = match scheme.to_ascii_lowercase().as_str() {
        "clickhouse" => ("http", 8123),
        "clickhouses" => ("https", 8443),
        other => {
            return Err(format!(
                "unknown scheme `{other}://` for ClickHouse; the url must look like {EXAMPLE}"
            ));
        }
    };
    let (auth, rest) = match rest.rsplit_once('@') {
        Some((a, r)) => (Some(a), r),
        None => (None, rest),
    };
    let (host, database) = rest.split_once('/').unwrap_or((rest, ""));
    if host.is_empty() || host.contains(['?', '#']) || database.contains(['?', '#', '/']) {
        return Err(format!("the ClickHouse url must look like {EXAMPLE}"));
    }
    let has_port = match host.rfind(']') {
        Some(end) => host[end..].contains(':'),
        None => host.contains(':'),
    };
    let base = if has_port {
        format!("{http}://{host}/")
    } else {
        format!("{http}://{host}:{port}/")
    };
    let (user, password) = match auth {
        Some(a) => match a.split_once(':') {
            Some((u, p)) => (Some(percent_decode(u)), Some(percent_decode(p))),
            None => (Some(percent_decode(a)), None),
        },
        None => (None, None),
    };
    Ok(Server {
        base,
        database: (!database.is_empty()).then(|| percent_decode(database)),
        user,
        password,
    })
}

/// Whether the url is well formed (`${...}` is filled in at run time).
pub(crate) fn check_url(url: &str) -> Result<(), String> {
    if url.contains("${") {
        return Ok(());
    }
    server(url).map(|_| ())
}

fn agent() -> ureq::Agent {
    crate::redirect::manual(ureq::Agent::config_builder())
        .timeout_connect(Some(Duration::from_secs(30)))
        .timeout_recv_response(Some(Duration::from_secs(600)))
        .http_status_as_error(false)
        .build()
        .into()
}

/// Sends one request: `params` go in the query string, `body` is the SQL or
/// the data. Returns the response body.
fn send(
    server: &Server,
    params: &[(&str, &str)],
    body: impl ureq::AsSendBody,
    length: Option<u64>,
) -> Result<Box<dyn Read>, String> {
    let mut req = agent()
        .post(&server.base)
        .header("User-Agent", concat!("hoppin/", env!("CARGO_PKG_VERSION")));
    if let Some(u) = &server.user {
        req = req.header("X-ClickHouse-User", u);
    }
    if let Some(p) = &server.password {
        req = req.header("X-ClickHouse-Key", p);
    }
    if let Some(n) = length {
        req = req.header("Content-Length", n.to_string());
    }
    if let Some(db) = &server.database {
        req = req.query("database", db);
    }
    for (k, v) in params {
        req = req.query(k, v);
    }
    let response = req
        .send(body)
        .map_err(|e| format!("cannot reach ClickHouse at {}: {e}", server.base))?;
    let status = response.status().as_u16();
    let mut reader = response.into_body().into_reader();
    if status != 200 {
        let mut text = Vec::new();
        // Best effort: the status is the error either way.
        let _ = (&mut reader).take(4096).read_to_end(&mut text);
        let text = String::from_utf8_lossy(&text);
        let text = text.trim();
        return Err(match status {
            401 | 403 => format!(
                "ClickHouse refused the user or password: {}",
                text.lines().next().unwrap_or_default()
            ),
            301..=308 => format!(
                "ClickHouse at {} answered with a redirect ({status}); use the address it points to",
                server.base
            ),
            _ => format!("ClickHouse error ({status}): {text}"),
        });
    }
    Ok(Box::new(reader))
}

/// `database.table` with each part quoted.
fn quote_table(table: &str) -> String {
    let quote = |p: &str| {
        let p = p
            .strip_prefix('`')
            .and_then(|p| p.strip_suffix('`'))
            .unwrap_or(p);
        format!("`{}`", p.replace('\\', "\\\\").replace('`', "\\`"))
    };
    match table.split_once('.') {
        Some((d, t)) => format!("{}.{}", quote(d), quote(t)),
        None => quote(table),
    }
}

/// What a ClickHouse column holds.
#[derive(Debug, Clone, PartialEq)]
enum Kind {
    Bool,
    /// Lowest and highest value (64 bits and fewer).
    Int(i128, i128),
    /// Wider integers: kept as text.
    BigInt,
    Float,
    Decimal(u32, u32),
    String,
    Fixed(usize),
    Date,
    Date32,
    DateTime,
    DateTime64(u32),
    Other,
}

#[derive(Debug, Clone)]
struct Column {
    name: String,
    declared: String,
    kind: Kind,
    nullable: bool,
}

fn inside<'a>(t: &'a str, name: &str) -> Option<&'a str> {
    t.strip_prefix(name)?.strip_prefix('(')?.strip_suffix(')')
}

fn parse_column(name: &str, declared: &str) -> Column {
    let mut t = declared.trim();
    let mut nullable = false;
    loop {
        if let Some(i) = inside(t, "LowCardinality") {
            t = i;
        } else if let Some(i) = inside(t, "Nullable") {
            t = i;
            nullable = true;
        } else {
            break;
        }
    }
    let args =
        |i: &str| -> Vec<u32> { i.split(',').filter_map(|x| x.trim().parse().ok()).collect() };
    let signed = |bits: u32| Kind::Int(-(1i128 << (bits - 1)), (1i128 << (bits - 1)) - 1);
    let unsigned = |bits: u32| Kind::Int(0, (1i128 << bits) - 1);
    let kind = match t {
        "Bool" => Kind::Bool,
        "Int8" => signed(8),
        "Int16" => signed(16),
        "Int32" => signed(32),
        "Int64" => signed(64),
        "UInt8" => unsigned(8),
        "UInt16" => unsigned(16),
        "UInt32" => unsigned(32),
        "UInt64" => unsigned(64),
        "Int128" | "Int256" | "UInt128" | "UInt256" => Kind::BigInt,
        "Float32" | "Float64" | "BFloat16" => Kind::Float,
        "String" => Kind::String,
        "Date" => Kind::Date,
        "Date32" => Kind::Date32,
        "DateTime" => Kind::DateTime,
        _ => {
            if let Some(i) = inside(t, "Decimal") {
                match args(i).as_slice() {
                    [p, s] => Kind::Decimal(*p, *s),
                    _ => Kind::Other,
                }
            } else if let Some(n) = inside(t, "FixedString").and_then(|n| n.trim().parse().ok()) {
                Kind::Fixed(n)
            } else if let Some(i) = inside(t, "DateTime64") {
                Kind::DateTime64(args(i).first().copied().unwrap_or(3))
            } else if inside(t, "DateTime").is_some() {
                Kind::DateTime
            } else {
                Kind::Other
            }
        }
    };
    Column {
        name: name.to_string(),
        declared: declared.to_string(),
        kind,
        nullable,
    }
}

fn json_text(s: &str) -> String {
    serde_json::Value::String(s.to_string()).to_string()
}

/// One value as JSON for `column`, or why it does not fit.
fn encode(column: &Column, value: &Value) -> Result<String, String> {
    let empty = match value {
        Value::Null => true,
        Value::Text(s) => {
            s.is_empty() && !matches!(column.kind, Kind::String | Kind::Fixed(_) | Kind::Other)
        }
        _ => false,
    };
    if empty {
        if column.nullable {
            return Ok("null".into());
        }
        return Err(format!(
            "there is no value, but the column is {} (not Nullable)",
            column.declared
        ));
    }
    let raw = value.to_string();
    let too_far = || format!("{raw:?} is out of range for {}", column.declared);
    let number = |ty| coerce(ty, &raw).map(|v| v.to_string());
    let date = |low: u16, high: (u16, u8, u8)| -> Result<String, String> {
        match coerce(ColumnType::Date, &raw)? {
            Value::Date(d) if d.year >= low && (d.year, d.month, d.day) <= high => {
                Ok(d.to_string())
            }
            _ => Err(too_far()),
        }
    };
    let time = |low: u16, high: (u16, u8, u8), digits: u32| -> Result<String, String> {
        match coerce(ColumnType::Timestamp, &raw)? {
            Value::Timestamp(t) => {
                if t.date.year < low || (t.date.year, t.date.month, t.date.day) > high {
                    return Err(too_far());
                }
                if t.nanos % 10u32.pow(9 - digits.min(9)) != 0 {
                    return Err(format!(
                        "{raw:?} has more decimal places of a second than {} keeps",
                        column.declared
                    ));
                }
                Ok(t.to_string())
            }
            _ => Err(too_far()),
        }
    };
    Ok(match &column.kind {
        Kind::Bool => match raw.trim().to_ascii_lowercase().as_str() {
            "true" | "1" => "true".into(),
            "false" | "0" => "false".into(),
            _ => return Err(format!("{raw:?} is not true or false (the column is Bool)")),
        },
        Kind::Int(low, high) => {
            let n = number(ColumnType::Integer)?;
            match n.parse::<i128>() {
                Ok(v) if v >= *low && v <= *high => v.to_string(),
                _ => return Err(too_far()),
            }
        }
        Kind::BigInt => json_text(&number(ColumnType::Integer)?),
        Kind::Float => number(ColumnType::Float)?,
        Kind::Decimal(p, s) => json_text(&number(ColumnType::Decimal {
            precision: Some(*p),
            scale: Some(*s),
        })?),
        Kind::String => json_text(&raw),
        Kind::Fixed(n) => {
            if raw.len() > *n {
                return Err(format!(
                    "{raw:?} is {} bytes, but the column is {}",
                    raw.len(),
                    column.declared
                ));
            }
            json_text(&raw)
        }
        Kind::Date => json_text(&date(1970, (2149, 6, 6))?),
        Kind::Date32 => json_text(&date(1900, (2299, 12, 31))?),
        Kind::DateTime => json_text(&time(1970, (2106, 2, 6), 0)?),
        Kind::DateTime64(d) => json_text(&time(1900, (2299, 12, 31), *d)?),
        // Arrays, maps and tuples are written as JSON text; the rest (UUID,
        // Enum, IP addresses) as strings, which ClickHouse checks itself.
        Kind::Other => {
            if raw.starts_with(['[', '{'])
                && serde_json::from_str::<serde_json::Value>(&raw).is_ok()
                && !raw.contains(['\n', '\r'])
            {
                raw.clone()
            } else {
                json_text(&raw)
            }
        }
    })
}

/// One line of a `JSONCompactEachRow...` answer.
fn array(line: &str) -> Result<Vec<serde_json::Value>, String> {
    serde_json::from_str(line).map_err(|_| {
        let text: String = line.trim().chars().take(500).collect();
        format!("ClickHouse stopped before the last row: {text}")
    })
}

fn read_line(r: &mut impl BufRead) -> Result<Option<String>, String> {
    let mut line = String::new();
    let n = r
        .read_line(&mut line)
        .map_err(|e| format!("the answer from ClickHouse broke off: {e}"))?;
    Ok((n > 0).then_some(line))
}

fn strings(line: &str) -> Result<Vec<String>, String> {
    Ok(array(line)?
        .into_iter()
        .map(|v| match v {
            serde_json::Value::String(s) => s,
            v => v.to_string(),
        })
        .collect())
}

fn data_type(column: &Column) -> DataType {
    match column.kind {
        Kind::Bool => DataType::Boolean,
        Kind::Int(_, high) if high <= i64::MAX as i128 => DataType::Integer,
        Kind::Int(..) => DataType::Decimal {
            precision: 20,
            scale: 0,
        },
        Kind::Float => DataType::Float,
        Kind::Decimal(p, s) if p <= 38 => DataType::Decimal {
            precision: p as u8,
            scale: s as u8,
        },
        Kind::Date | Kind::Date32 => DataType::Date,
        Kind::DateTime | Kind::DateTime64(_) => DataType::Timestamp,
        _ => DataType::String,
    }
}

fn decode(column: &Column, v: serde_json::Value) -> Result<Value, String> {
    use serde_json::Value as Json;
    let text = match v {
        Json::Null => return Ok(Value::Null),
        Json::String(s) => s,
        v => v.to_string(),
    };
    let bad = |what: &str| format!("column `{}`: {text:?} is not {what}", column.name);
    Ok(match data_type(column) {
        DataType::Boolean => Value::Bool(matches!(text.as_str(), "true" | "1")),
        // FixedString is padded with zero bytes.
        DataType::String if matches!(column.kind, Kind::Fixed(_)) => {
            Value::Text(text.trim_end_matches('\0').to_string())
        }
        DataType::Integer => Value::Int(text.parse().map_err(|_| bad("a whole number"))?),
        DataType::Decimal { .. } => Value::decimal(&text).ok_or_else(|| bad("a decimal"))?,
        DataType::Float => Value::Float(text.parse().map_err(|_| bad("a number"))?),
        DataType::Date => {
            Value::Date(hoppin_core::date::parse_date(&text).ok_or_else(|| bad("a date"))?)
        }
        DataType::Timestamp => Value::Timestamp(
            hoppin_core::date::parse_timestamp(&text).ok_or_else(|| bad("a date and time"))?,
        ),
        _ => Value::Text(text),
    })
}

/// Rows of a query, read as they arrive.
pub(crate) struct Source {
    reader: BufReader<Box<dyn Read>>,
    columns: Vec<Column>,
    schema: Schema,
    row: u64,
}

impl Source {
    pub(crate) fn open(o: &ClickHouseOptions) -> Result<Source, String> {
        let server = server(&o.url)?;
        let sql = match (&o.query, &o.table) {
            (Some(q), _) => q.trim().trim_end_matches(';').to_string(),
            (None, Some(t)) => format!("SELECT * FROM {}", quote_table(t)),
            (None, None) => return Err("`query` or `table` is missing".into()),
        };
        let params = [
            ("default_format", "JSONCompactEachRowWithNamesAndTypes"),
            ("output_format_json_quote_64bit_integers", "1"),
            ("output_format_json_quote_decimals", "1"),
            ("output_format_json_quote_denormals", "1"),
        ];
        let body = send(&server, &params, sql.as_str(), None)?;
        let mut reader = BufReader::new(body);
        let (Some(names), Some(types)) = (read_line(&mut reader)?, read_line(&mut reader)?) else {
            return Err(
                "the query gave no columns; it must be a SELECT without its own FORMAT".into(),
            );
        };
        let (names, types) = (strings(&names)?, strings(&types)?);
        let columns: Vec<Column> = names
            .iter()
            .zip(&types)
            .map(|(n, t)| parse_column(n, t))
            .collect();
        let schema = Schema::new(
            columns
                .iter()
                .map(|c| Field::new(&c.name, data_type(c)))
                .collect(),
        );
        Ok(Source {
            reader,
            columns,
            schema,
            row: 0,
        })
    }
}

impl RecordSource for Source {
    fn schema(&self) -> &Schema {
        &self.schema
    }

    fn next_item(&mut self) -> Result<Option<Item>, DataError> {
        let row = self.row + 1;
        let err = |m: String| DataError::new(Location::default(), format!("row {row}: {m}"));
        let Some(line) = read_line(&mut self.reader).map_err(err)? else {
            return Ok(None);
        };
        let items = array(&line).map_err(err)?;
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
            .map(|(c, v)| decode(c, v))
            .collect::<Result<_, _>>()
            .map_err(err)?;
        self.row = row;
        Ok(Some(Item::Row(Row { row, values })))
    }

    fn name(&self) -> String {
        "ClickHouse".into()
    }
}

/// Keeps the rows until the run succeeds, then appends them in one request.
pub(crate) struct Output {
    step: String,
    options: ClickHouseOptions,
    /// The table's column of each input column.
    columns: Vec<Column>,
    target: Option<(Server, String)>,
    spool: Option<BufWriter<File>>,
    rows: u64,
}

impl Output {
    pub(crate) fn new(step: &str, options: ClickHouseOptions) -> Output {
        Output {
            step: step.to_string(),
            options,
            columns: Vec::new(),
            target: None,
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
        let table = self.options.table.as_deref().ok_or("`table` is missing")?;
        let quoted = quote_table(table);
        let sql = format!("DESCRIBE TABLE {quoted}");
        let params = [("default_format", "JSONCompactEachRow")];
        let mut reader = BufReader::new(send(&server, &params, sql.as_str(), None)?);
        let mut all = Vec::new();
        while let Some(line) = read_line(&mut reader)? {
            let v = strings(&line)?;
            let [name, declared, default, ..] = v.as_slice() else {
                return Err("unexpected answer to DESCRIBE TABLE".into());
            };
            // MATERIALIZED and ALIAS columns are computed by ClickHouse.
            all.push((
                parse_column(name, declared),
                matches!(default.as_str(), "MATERIALIZED" | "ALIAS"),
            ));
        }
        self.columns = input
            .fields
            .iter()
            .map(|f| match all.iter().find(|(c, _)| c.name == f.name) {
                Some((_, true)) => Err(format!(
                    "column `{}` of {table} is computed by ClickHouse; remove it before this step",
                    f.name
                )),
                Some((c, false)) => Ok(c.clone()),
                None => Err(format!(
                    "table {table} has no column `{}`{}; its columns are: {}",
                    f.name,
                    crate::suggest::closest(&f.name, all.iter().map(|(c, _)| c.name.as_str()))
                        .map(|s| format!(" (did you mean `{s}`?)"))
                        .unwrap_or_default(),
                    all.iter()
                        .map(|(c, _)| c.name.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                )),
            })
            .collect::<Result<_, _>>()?;
        let names: Vec<&str> = self.columns.iter().map(|c| c.name.as_str()).collect();
        let columns: Vec<String> = names.iter().map(|n| quote_name(n)).collect();
        let insert = format!(
            "INSERT INTO {quoted} ({}) FORMAT JSONCompactEachRow",
            columns.join(", ")
        );
        self.target = Some((server, insert));
        self.spool =
            Some(BufWriter::new(tempfile::tempfile().map_err(|e| {
                format!("cannot create a temporary file: {e}")
            })?));
        Ok(())
    }

    fn keep(&mut self, row: &Row) -> Result<(), String> {
        let mut line = String::from("[");
        for (i, (column, value)) in self.columns.iter().zip(&row.values).enumerate() {
            if i > 0 {
                line.push(',');
            }
            line.push_str(
                &encode(column, value).map_err(|e| format!("column `{}`: {e}", column.name))?,
            );
        }
        line.push_str("]\n");
        let spool = self.spool.as_mut().ok_or("the table was not opened")?;
        spool
            .write_all(line.as_bytes())
            .map_err(|e| format!("cannot write the temporary file: {e}"))?;
        self.rows += 1;
        Ok(())
    }
}

/// A column name quoted (never split on dots: `a.b` is one column).
fn quote_name(name: &str) -> String {
    format!("`{}`", name.replace('\\', "\\\\").replace('`', "\\`"))
}

/// An output of the run: rows are kept by [`Output::write`] and sent when
/// the run commits.
impl Output {
    pub(crate) fn begin(&mut self, input: &Schema) -> Result<(), DataError> {
        self.open(input).map_err(|e| self.error(0, e))
    }

    pub(crate) fn write(&mut self, row: &Row) -> Result<(), DataError> {
        self.keep(row).map_err(|e| self.error(row.row, e))
    }

    pub(crate) fn pending(&mut self) -> Option<Box<dyn Commit + Send>> {
        let (server, insert) = self.target.take()?;
        let spool = self.spool.take()?;
        (self.rows > 0).then(|| {
            Box::new(Append {
                step: self.step.clone(),
                server,
                insert,
                spool,
                rows: self.rows,
            }) as Box<dyn Commit + Send>
        })
    }
}

struct Append {
    step: String,
    server: Server,
    insert: String,
    spool: BufWriter<File>,
    rows: u64,
}

impl Commit for Append {
    fn commit(self: Box<Self>) -> Result<(), String> {
        let Append {
            step,
            server,
            insert,
            spool,
            rows,
        } = *self;
        let fail = |m: String| {
            format!(
                "step `{step}`: {m}. ClickHouse has no transactions: check the table before running again, some of the {rows} rows may be there"
            )
        };
        let mut file = spool
            .into_inner()
            .map_err(|e| format!("step `{step}`: cannot write the temporary file: {e}"))?;
        let length = file
            .stream_position()
            .and_then(|n| file.rewind().map(|_| n))
            .map_err(|e| format!("step `{step}`: cannot read the temporary file: {e}"))?;
        let params = [
            ("query", insert.as_str()),
            // Nothing left out or filled in silently.
            ("input_format_null_as_default", "0"),
            ("input_format_skip_unknown_fields", "0"),
            // Answer only when the rows are written.
            ("async_insert", "0"),
            ("wait_end_of_query", "1"),
        ];
        let mut answer = send(&server, &params, &file, Some(length)).map_err(fail)?;
        std::io::copy(&mut answer, &mut std::io::sink())
            .map_err(|e| fail(format!("the answer from ClickHouse broke off: {e}")))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_reading_statements_are_seen_as_reading() {
        for q in [
            "SELECT 1",
            " -- a\n/* b */ (select 1)",
            "WITH t AS (SELECT 1) SELECT * FROM t",
        ] {
            assert!(reads_only(q), "{q}");
        }
        for q in [
            "INSERT INTO t VALUES (1)",
            "drop table t",
            "/* SELECT */ DELETE FROM t",
            "",
        ] {
            assert!(!reads_only(q), "{q}");
        }
    }

    #[test]
    fn url_parts_and_password() {
        let s = server("clickhouse://u:p%40ss@h/db").unwrap();
        assert_eq!(s.base, "http://h:8123/");
        assert_eq!(s.password.as_deref(), Some("p@ss"));
        assert_eq!(s.database.as_deref(), Some("db"));
        assert_eq!(
            server("clickhouses://[::1]").unwrap().base,
            "https://[::1]:8443/"
        );
        let e = server("https://u:secret@h").unwrap_err();
        assert!(!e.contains("secret"), "{e}");
    }

    #[test]
    fn values_that_clickhouse_would_change_are_errors() {
        let col = |t: &str| parse_column("c", t);
        let text = |s: &str| Value::Text(s.into());
        for (ty, v) in [
            ("Int8", "200"),
            ("UInt32", "-1"),
            ("Decimal(14, 2)", "1.005"),
            ("Date", "1969-12-31"),
            ("DateTime", "2026-01-01 00:00:00.5"),
            ("FixedString(4)", "abcde"),
            ("Int32", ""),
        ] {
            assert!(encode(&col(ty), &text(v)).is_err(), "{ty} {v}");
        }
        assert_eq!(encode(&col("Nullable(Int32)"), &text("")).unwrap(), "null");
        assert_eq!(encode(&col("String"), &text("")).unwrap(), "\"\"");
        assert_eq!(
            encode(
                &col("LowCardinality(Nullable(Decimal(9, 2)))"),
                &text("1,234.5")
            )
            .unwrap(),
            "\"1234.5\""
        );
        assert_eq!(
            encode(&col("Array(String)"), &text("[\"a\"]")).unwrap(),
            "[\"a\"]"
        );
    }

    #[test]
    fn table_names_are_quoted() {
        assert_eq!(quote_table("db.ta`b"), "`db`.`ta\\`b`");
        assert_eq!(quote_name("a.b"), "`a.b`");
    }
}
