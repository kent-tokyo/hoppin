//! Firebird 3 and later: read a table or a query, and append to a table.
//!
//! The url is `firebird://user:password@host:3050/path/to/data.fdb` (or a
//! database alias after the host); the password may be in
//! `HOPPIN_FIREBIRD_PASSWORD` instead. Rows are appended in one
//! transaction: all of them or none.

use std::fs::File;
use std::io::{BufRead, BufReader, BufWriter, Seek, Write};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};

use hoppin_core::data::{
    DataError, DataType, Field, Item, Location, RecordSource, Row, Schema, Value,
};
use hoppin_core::date::{Date, Timestamp, parse_date, parse_timestamp};
use rsfbclient::{
    ColumnDesc, Connection, Queryable, RustFbClient, SqlType, Statement, StmtType, Transaction,
    builder_pure_rust, charset,
    prelude::{TransactionConfiguration, transaction_builder},
};
use serde_json::Value as Json;

use crate::transform::Commit;

/// Rows handed over at a time.
const BATCH: usize = 512;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FirebirdOptions {
    pub url: String,
    pub query: Option<String>,
    pub table: Option<String>,
}

const EXAMPLE: &str = "firebird://user:password@host:3050/path/to/data.fdb";

// The type codes of the Firebird protocol.
const TEXT: u32 = 452;
const VARYING: u32 = 448;
const SHORT: u32 = 500;
const LONG: u32 = 496;
const INT64: u32 = 580;
const INT128: u32 = 32752;
const FLOAT: u32 = 482;
const DOUBLE: u32 = 480;
const DATE: u32 = 570;
const TIME: u32 = 560;
const TIMESTAMP: u32 = 510;
const BLOB: u32 = 520;
const BOOLEAN: u32 = 32764;
/// The character set of binary strings.
const OCTETS: i16 = 1;

#[derive(Debug)]
struct Server {
    host: String,
    port: u16,
    database: String,
    user: String,
    password: String,
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = |c: u8| char::from(c).to_digit(16);
        if b[i] == b'%'
            && let (Some(h), Some(l)) = (
                b.get(i + 1).and_then(|c| hex(*c)),
                b.get(i + 2).and_then(|c| hex(*c)),
            )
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

/// Checks the form of the URL, without ever repeating it (it holds the
/// password).
fn server(url: &str) -> Result<Server, String> {
    let bad = || format!("the Firebird url must look like {EXAMPLE}");
    let rest = url.strip_prefix("firebird://").ok_or_else(bad)?;
    let (auth, rest) = match rest.rsplit_once('@') {
        Some((a, r)) => (Some(a), r),
        None => (None, rest),
    };
    let (host, database) = rest.split_once('/').ok_or_else(bad)?;
    let (host, port) = match host.rsplit_once(':') {
        Some((h, p)) if !p.contains(']') => (h, p.parse().map_err(|_| bad())?),
        _ => (host, 3050),
    };
    let host = host.trim_start_matches('[').trim_end_matches(']');
    if host.is_empty() || database.is_empty() {
        return Err(bad());
    }
    // A path of the server, a Windows path or an alias.
    let database = percent_decode(database);
    let windows = database.as_bytes().get(1) == Some(&b':');
    let database = if windows || !database.contains('/') || database.starts_with('/') {
        database
    } else {
        format!("/{database}")
    };
    let (user, password) = match auth {
        Some(a) => match a.split_once(':') {
            Some((u, p)) => (percent_decode(u), Some(percent_decode(p))),
            None => (percent_decode(a), None),
        },
        None => (String::new(), None),
    };
    let password = password.or_else(|| {
        std::env::var("HOPPIN_FIREBIRD_PASSWORD")
            .ok()
            .filter(|p| !p.is_empty())
    });
    Ok(Server {
        host: host.to_string(),
        port,
        database,
        user: if user.is_empty() {
            "SYSDBA".into()
        } else {
            user
        },
        password: password.unwrap_or_default(),
    })
}

/// Whether the url is well formed (`${...}` is filled in at run time).
pub(crate) fn check_url(url: &str) -> Result<(), String> {
    if url.contains("${") {
        return Ok(());
    }
    server(url).map(|_| ())
}

fn connect(url: &str) -> Result<Connection<RustFbClient>, String> {
    let s = server(url)?;
    if s.password.is_empty() {
        return Err("Firebird needs a password, in the url or HOPPIN_FIREBIRD_PASSWORD".into());
    }
    builder_pure_rust()
        .host(s.host.as_str())
        .port(s.port)
        .db_name(s.database.as_str())
        .user(s.user.as_str())
        .pass(s.password.as_str())
        .charset(charset::UTF_8)
        .connect()
        .map_err(|e| format!("cannot connect to Firebird at {}:{}: {e}", s.host, s.port))
}

fn quote(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

/// The table as the database spells it: as written, else in capitals as a
/// name created without quotes is.
fn find_table(conn: &mut Connection<RustFbClient>, table: &str) -> Result<String, String> {
    let names: Vec<(String,)> = conn
        .query(
            "SELECT TRIM(RDB$RELATION_NAME) FROM RDB$RELATIONS \
             WHERE COALESCE(RDB$SYSTEM_FLAG, 0) = 0",
            (),
        )
        .map_err(|e| e.to_string())?;
    let names: Vec<String> = names.into_iter().map(|n| n.0).collect();
    [table.to_string(), table.to_uppercase()]
        .into_iter()
        .find(|t| names.contains(t))
        .ok_or_else(|| {
            format!(
                "the database has no table `{table}`{}",
                crate::suggest::closest(table, names.iter().map(String::as_str))
                    .map(|s| format!(" (did you mean `{s}`?)"))
                    .unwrap_or_default()
            )
        })
}

fn data_type(c: &ColumnDesc) -> DataType {
    let scale = c.scale.unsigned_abs().min(37) as u8;
    let number = |precision| {
        if scale == 0 && precision < 19 {
            DataType::Integer
        } else {
            DataType::Decimal { precision, scale }
        }
    };
    match c.sql_type & !1 {
        SHORT => number(if scale == 0 { 4 } else { 5 }),
        LONG => number(if scale == 0 { 9 } else { 10 }),
        INT64 => number(if scale == 0 { 18 } else { 19 }),
        INT128 => DataType::Decimal {
            precision: 38,
            scale,
        },
        FLOAT | DOUBLE => DataType::Float,
        DATE => DataType::Date,
        TIMESTAMP => DataType::Timestamp,
        BOOLEAN => DataType::Boolean,
        _ => DataType::String,
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn decode(c: &ColumnDesc, v: SqlType) -> Result<Value, String> {
    let kind = c.sql_type & !1;
    Ok(match v {
        SqlType::Null => Value::Null,
        SqlType::Integer(i) if kind == INT128 => Value::Decimal(i.to_string()),
        SqlType::Integer(i) => Value::Int(i),
        SqlType::Int128(i) => Value::Decimal(i.to_string()),
        SqlType::Decimal(d) => Value::Decimal(d.to_string()),
        // The shortest digits of a 4-byte number, so 0.1 stays 0.1.
        SqlType::Floating(f) if kind == FLOAT => {
            Value::Float((f as f32).to_string().parse().unwrap_or(f))
        }
        SqlType::Floating(f) => Value::Float(f),
        SqlType::Boolean(b) => Value::Bool(b),
        SqlType::Text(s) if kind == TEXT => Value::Text(s.trim_end_matches(' ').to_string()),
        SqlType::Text(s) | SqlType::TextBlob(s) => Value::Text(s),
        SqlType::Binary(b) | SqlType::Octets(b) => Value::Text(hex(&b)),
        SqlType::Timestamp(t) => {
            let (year, month, day) = t.date_parts();
            let (hour, minute, second, fraction) = t.time_parts();
            let time = || {
                let mut s = format!("{hour:02}:{minute:02}:{second:02}");
                if fraction != 0 {
                    s.push_str(&format!(".{fraction:04}"));
                }
                s
            };
            if kind == TIME {
                return Ok(Value::Text(time()));
            }
            let date = u16::try_from(year)
                .ok()
                .and_then(|y| Date::new(y, month as u8, day as u8))
                .ok_or("a date out of range")?;
            if kind == DATE {
                Value::Date(date)
            } else {
                Value::Timestamp(Timestamp {
                    date,
                    hour: hour as u8,
                    minute: minute as u8,
                    second: second as u8,
                    nanos: fraction * 100_000,
                })
            }
        }
        _ => return Err("a type this cannot read (arrays are not supported)".into()),
    })
}

fn read_only() -> TransactionConfiguration {
    transaction_builder().read_only().build()
}

/// The select of a source and, sent first, its columns.
fn scan(
    o: &FirebirdOptions,
    columns: &SyncSender<Result<Vec<ColumnDesc>, String>>,
    rows: &SyncSender<Result<Vec<Vec<Value>>, String>>,
) -> Result<(), String> {
    let text = |e: rsfbclient::FbError| e.to_string();
    let mut conn = connect(&o.url)?;
    let sql = match (&o.query, &o.table) {
        (Some(q), _) => q.trim().trim_end_matches(';').to_string(),
        (None, Some(t)) => format!("SELECT * FROM {}", quote(&find_table(&mut conn, t)?)),
        (None, None) => return Err("`query` or `table` is missing".into()),
    };
    let mut tr = Transaction::new(&mut conn, read_only()).map_err(text)?;
    let mut statement = Statement::prepare(&mut tr, &sql, false).map_err(text)?;
    if statement.statement_type() != StmtType::Select {
        return Err("the query must be a SELECT".into());
    }
    let described = statement.describe().map_err(text)?.columns;
    if columns.send(Ok(described.clone())).is_err() {
        return Ok(());
    }
    let mut batch = Vec::with_capacity(BATCH);
    for row in statement.query::<rsfbclient::Row, _>(()).map_err(text)? {
        let row = row.map_err(text)?;
        let values = described
            .iter()
            .zip(row.cols)
            .map(|(d, c)| decode(d, c.value).map_err(|e| format!("column `{}`: {e}", d.name)))
            .collect::<Result<Vec<_>, _>>()?;
        batch.push(values);
        // The reader stopped listening: stop reading.
        if batch.len() == BATCH && rows.send(Ok(std::mem::take(&mut batch))).is_err() {
            return Ok(());
        }
    }
    let _ = rows.send(Ok(batch));
    Ok(())
}

pub(crate) struct Source {
    schema: Schema,
    batches: Receiver<Result<Vec<Vec<Value>>, String>>,
    batch: std::vec::IntoIter<Vec<Value>>,
    n: u64,
}

impl Source {
    pub(crate) fn open(o: &FirebirdOptions) -> Result<Source, String> {
        let (send_columns, columns) = sync_channel(1);
        let (send, batches) = sync_channel(2);
        let o = o.clone();
        std::thread::spawn(move || {
            if let Err(e) = scan(&o, &send_columns, &send) {
                // Whichever the source is waiting for.
                let _ = send_columns.send(Err(e.clone()));
                let _ = send.send(Err(e));
            }
        });
        let columns = columns
            .recv()
            .map_err(|_| "the Firebird reader stopped".to_string())??;
        let schema = Schema::new(
            columns
                .iter()
                .map(|c| Field::new(c.name.clone(), data_type(c)))
                .collect(),
        );
        Ok(Source {
            schema,
            batches,
            batch: Vec::new().into_iter(),
            n: 0,
        })
    }
}

impl RecordSource for Source {
    fn schema(&self) -> &Schema {
        &self.schema
    }

    fn next_item(&mut self) -> Result<Option<Item>, DataError> {
        loop {
            if let Some(values) = self.batch.next() {
                self.n += 1;
                return Ok(Some(Item::Row(Row {
                    row: self.n,
                    values,
                })));
            }
            match self.batches.recv() {
                Ok(Ok(rows)) => self.batch = rows.into_iter(),
                Ok(Err(e)) => {
                    return Err(DataError::new(
                        Location::default(),
                        format!("row {}: {e}", self.n + 1),
                    ));
                }
                Err(_) => return Ok(None),
            }
        }
    }

    fn name(&self) -> String {
        "Firebird".into()
    }
}

/// The digits after the point, trailing zeros aside.
fn places(decimal: &str) -> usize {
    decimal
        .split_once('.')
        .map_or(0, |(_, f)| f.trim_end_matches('0').len())
}

/// A value as it is kept until the commit: null, true or false, text, or
/// `{"b": hex}` for bytes. Refused when Firebird would change it.
fn encode(c: &ColumnDesc, value: &Value) -> Result<Json, String> {
    let kind = c.sql_type & !1;
    if matches!(value, Value::Null) {
        return Ok(Json::Null);
    }
    let text = value.to_string();
    let binary = (matches!(kind, TEXT | VARYING) && c.sub_type & 0xFF == OCTETS)
        || (kind == BLOB && c.sub_type != 1);
    if matches!(kind, TEXT | VARYING | BLOB) {
        if binary {
            let even = text.len().is_multiple_of(2);
            if !even || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err(format!("`{text}` is not hexadecimal, for a binary column"));
            }
            return Ok(serde_json::json!({ "b": text }));
        }
        return Ok(Json::String(text));
    }
    let t = text.trim();
    if t.is_empty() {
        return Ok(Json::Null);
    }
    let not = |what: &str| format!("`{text}` is not {what}");
    Ok(match kind {
        SHORT | LONG | INT64 | INT128 => {
            let plain = t.strip_prefix('+').unwrap_or(t);
            Value::decimal(plain).ok_or_else(|| not("a number"))?;
            let scale = usize::from(c.scale.unsigned_abs());
            if places(plain) > scale {
                return Err(format!(
                    "`{text}` has more decimal places than the {scale} of the column; round it first"
                ));
            }
            // Zeros past the scale are left out.
            match plain.split_once('.') {
                Some((whole, part)) if part.len() > scale => Json::String(if scale == 0 {
                    whole.to_string()
                } else {
                    format!("{whole}.{}", &part[..scale])
                }),
                _ => Json::String(plain.to_string()),
            }
        }
        FLOAT | DOUBLE => {
            t.parse::<f64>()
                .ok()
                .filter(|x| x.is_finite())
                .ok_or_else(|| not("a number"))?;
            Json::String(t.to_string())
        }
        BOOLEAN => match t.to_ascii_lowercase().as_str() {
            "true" | "1" => Json::Bool(true),
            "false" | "0" => Json::Bool(false),
            _ => return Err(not("true or false")),
        },
        DATE => {
            let date = match value {
                Value::Date(d) => Some(*d),
                Value::Timestamp(s) if (s.hour, s.minute, s.second, s.nanos) == (0, 0, 0, 0) => {
                    Some(s.date)
                }
                _ => parse_date(t),
            };
            Json::String(date.ok_or_else(|| not("a date"))?.to_string())
        }
        TIMESTAMP => {
            let at = match value {
                Value::Timestamp(s) => Some(*s),
                _ => parse_timestamp(t).or_else(|| {
                    parse_date(t).map(|date| Timestamp {
                        date,
                        hour: 0,
                        minute: 0,
                        second: 0,
                        nanos: 0,
                    })
                }),
            };
            let at = at.ok_or_else(|| not("a date and time"))?;
            if at.nanos % 100_000 != 0 {
                return Err(format!(
                    "`{text}` is finer than the 4 digits after the second Firebird keeps"
                ));
            }
            Json::String(format!(
                "{} {:02}:{:02}:{:02}.{:04}",
                at.date,
                at.hour,
                at.minute,
                at.second,
                at.nanos / 100_000
            ))
        }
        TIME => {
            if places(t) > 4 {
                return Err(format!(
                    "`{text}` is finer than the 4 digits after the second Firebird keeps"
                ));
            }
            Json::String(t.to_string())
        }
        // Time zones and DECFLOAT: Firebird reads the text.
        _ => Json::String(t.to_string()),
    })
}

fn param(c: &ColumnDesc, v: Json) -> Result<SqlType, String> {
    Ok(match v {
        Json::Null => SqlType::Null,
        Json::Bool(b) => SqlType::Boolean(b),
        Json::String(s) if c.sql_type & !1 == BLOB => SqlType::TextBlob(s),
        Json::String(s) => SqlType::Text(s),
        Json::Object(o) => {
            let digits = o.get("b").and_then(Json::as_str).unwrap_or_default();
            SqlType::Binary(
                digits
                    .as_bytes()
                    .chunks(2)
                    .map(|p| {
                        std::str::from_utf8(p)
                            .ok()
                            .and_then(|p| u8::from_str_radix(p, 16).ok())
                            .ok_or("a damaged temporary file")
                    })
                    .collect::<Result<_, _>>()?,
            )
        }
        _ => return Err("a damaged temporary file".into()),
    })
}

/// Keeps the rows until the run succeeds, then appends them in one
/// transaction.
pub(crate) struct Output {
    step: String,
    options: FirebirdOptions,
    /// The table's column of each input column.
    columns: Vec<ColumnDesc>,
    insert: Option<String>,
    spool: Option<BufWriter<File>>,
    rows: u64,
}

impl Output {
    pub(crate) fn new(step: &str, options: FirebirdOptions) -> Output {
        Output {
            step: step.to_string(),
            options,
            columns: Vec::new(),
            insert: None,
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
        let text = |e: rsfbclient::FbError| e.to_string();
        let mut conn = connect(&self.options.url)?;
        let table = self.options.table.as_deref().ok_or("`table` is missing")?;
        let table = find_table(&mut conn, table)?;
        let all = {
            let mut tr = Transaction::new(&mut conn, read_only()).map_err(text)?;
            let sql = format!("SELECT * FROM {}", quote(&table));
            let mut statement = Statement::prepare(&mut tr, &sql, false).map_err(text)?;
            statement.describe().map_err(text)?.columns
        };
        self.columns = input
            .fields
            .iter()
            .map(|f| {
                let exact = all.iter().find(|c| c.name == f.name);
                exact
                    .or_else(|| all.iter().find(|c| c.name == f.name.to_uppercase()))
                    .cloned()
                    .ok_or_else(|| {
                        let names: Vec<&str> = all.iter().map(|c| c.name.as_str()).collect();
                        format!(
                            "table {table} has no column `{}`{}; its columns are: {}",
                            f.name,
                            crate::suggest::closest(&f.name, names.iter().copied())
                                .map(|s| format!(" (did you mean `{s}`?)"))
                                .unwrap_or_default(),
                            names.join(", ")
                        )
                    })
            })
            .collect::<Result<_, _>>()?;
        let names: Vec<String> = self.columns.iter().map(|c| quote(&c.name)).collect();
        let marks = vec!["?"; names.len()];
        self.insert = Some(format!(
            "INSERT INTO {} ({}) VALUES ({})",
            quote(&table),
            names.join(", "),
            marks.join(", ")
        ));
        self.spool =
            Some(BufWriter::new(tempfile::tempfile().map_err(|e| {
                format!("cannot create a temporary file: {e}")
            })?));
        Ok(())
    }

    fn keep(&mut self, row: &Row) -> Result<(), String> {
        let values = self
            .columns
            .iter()
            .zip(&row.values)
            .map(|(c, v)| encode(c, v).map_err(|e| format!("column `{}`: {e}", c.name)))
            .collect::<Result<Vec<_>, _>>()?;
        let spool = self.spool.as_mut().ok_or("the table was not opened")?;
        writeln!(spool, "{}", Json::Array(values))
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
        let insert = self.insert.take()?;
        let spool = self.spool.take()?;
        (self.rows > 0).then(|| {
            Box::new(Append {
                step: self.step.clone(),
                url: self.options.url.clone(),
                columns: std::mem::take(&mut self.columns),
                insert,
                spool,
            }) as Box<dyn Commit + Send>
        })
    }
}

struct Append {
    step: String,
    url: String,
    columns: Vec<ColumnDesc>,
    insert: String,
    spool: BufWriter<File>,
}

impl Append {
    fn send(self) -> Result<(), String> {
        let temp = |e: std::io::Error| format!("cannot read the temporary file: {e}");
        let mut file = self
            .spool
            .into_inner()
            .map_err(|e| format!("cannot write the temporary file: {e}"))?;
        file.rewind().map_err(temp)?;
        let text = |e: rsfbclient::FbError| e.to_string();
        let mut conn = connect(&self.url)?;
        let config = transaction_builder().read_write().build();
        let mut tr = Transaction::new(&mut conn, config).map_err(text)?;
        {
            let mut statement = Statement::prepare(&mut tr, &self.insert, false).map_err(text)?;
            for (n, line) in BufReader::new(file).lines().enumerate() {
                let values: Vec<Json> = serde_json::from_str(&line.map_err(temp)?)
                    .map_err(|_| "a damaged temporary file")?;
                let params = self
                    .columns
                    .iter()
                    .zip(values)
                    .map(|(c, v)| param(c, v))
                    .collect::<Result<Vec<_>, _>>()?;
                statement
                    .execute(params)
                    .map_err(|e| format!("row {} of the output: {e}", n + 1))?;
            }
        }
        tr.commit().map_err(text)
    }
}

impl Commit for Append {
    fn commit(self: Box<Self>) -> Result<(), String> {
        let step = self.step.clone();
        // A transaction that is not committed is rolled back.
        self.send()
            .map_err(|e| format!("step `{step}`: {e}; no row was added"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn url_parts() {
        let s = server("firebird://me:p%40ss@db:3051/var/lib/a.fdb").unwrap();
        assert_eq!(
            (s.host.as_str(), s.port, s.database.as_str()),
            ("db", 3051, "/var/lib/a.fdb")
        );
        assert_eq!(s.password, "p@ss");
        assert_eq!(
            server("firebird://h/C:/a.fdb").unwrap().database,
            "C:/a.fdb"
        );
        assert_eq!(
            server("firebird://h/employee").unwrap().database,
            "employee"
        );
        let e = server("firebird://me:secret@/x").unwrap_err();
        assert!(!e.contains("secret"), "{e}");
    }
}
