//! Cassandra and ScyllaDB: read a table or a query, and write rows by
//! primary key.
//!
//! The url is `cassandra://user:password@host1,host2:9042/keyspace`, or
//! `cassandras://` for TLS; the password may be in
//! `HOPPIN_CASSANDRA_PASSWORD` instead. An `INSERT` replaces the row with
//! the same primary key, so running again writes the same rows again.

use std::fs::File;
use std::io::{BufRead, BufReader, BufWriter, Seek, Write};
use std::net::IpAddr;
use std::str::FromStr;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};

use futures_util::StreamExt;
use hoppin_core::data::{
    DataError, DataType, Field, Item, Location, RecordSource, Row, Schema, Value,
};
use hoppin_core::date::{Date, Timestamp, parse_date, parse_timestamp};
use num_bigint::BigInt;
use scylla::client::session::Session;
use scylla::client::session_builder::SessionBuilder;
use scylla::frame::response::result::{CollectionType, ColumnType, NativeType};
use scylla::value::{CqlDate, CqlDecimal, CqlTime, CqlTimestamp, CqlTimeuuid, CqlValue, CqlVarint};
use serde_json::Value as Json;

use crate::transform::Commit;

/// Rows handed over at a time.
const BATCH: usize = 512;
/// Inserts on their way at the same time.
const IN_FLIGHT: usize = 32;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CassandraOptions {
    pub url: String,
    pub query: Option<String>,
    pub table: Option<String>,
}

const EXAMPLE: &str = "cassandra://user:password@host:9042/keyspace (cassandras:// for TLS)";

#[derive(Debug)]
struct Server {
    tls: bool,
    nodes: Vec<String>,
    keyspace: Option<String>,
    user: Option<String>,
    password: Option<String>,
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
    let bad = || format!("the Cassandra url must look like {EXAMPLE}");
    let (scheme, rest) = url.split_once("://").ok_or_else(bad)?;
    let tls = match scheme {
        "cassandra" | "scylla" => false,
        "cassandras" | "scyllas" => true,
        _ => return Err(bad()),
    };
    let (auth, rest) = match rest.rsplit_once('@') {
        Some((a, r)) => (Some(a), r),
        None => (None, rest),
    };
    let (hosts, keyspace) = rest.split_once('/').unwrap_or((rest, ""));
    if keyspace.contains(['/', '?', '#']) || hosts.contains(['?', '#']) {
        return Err(bad());
    }
    let nodes = hosts
        .split(',')
        .map(|h| {
            if h.is_empty() {
                return Err(bad());
            }
            let has_port = match h.rfind(']') {
                Some(end) => h[end..].contains(':'),
                None => h.contains(':'),
            };
            Ok(if has_port {
                h.to_string()
            } else {
                format!("{h}:9042")
            })
        })
        .collect::<Result<_, _>>()?;
    let (user, password) = match auth {
        Some(a) => match a.split_once(':') {
            Some((u, p)) => (Some(percent_decode(u)), Some(percent_decode(p))),
            None => (Some(percent_decode(a)), None),
        },
        None => (None, None),
    };
    let password = password.or_else(|| {
        std::env::var("HOPPIN_CASSANDRA_PASSWORD")
            .ok()
            .filter(|p| !p.is_empty())
    });
    Ok(Server {
        tls,
        nodes,
        keyspace: (!keyspace.is_empty()).then(|| percent_decode(keyspace)),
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

fn tls_config() -> Result<Arc<rustls::ClientConfig>, String> {
    use rustls::pki_types::{CertificateDer, pem::PemObject};
    let mut roots = rustls::RootCertStore::empty();
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    if let Some(file) = std::env::var_os("HOPPIN_CASSANDRA_CA") {
        let bad = |e: &dyn std::fmt::Display| format!("HOPPIN_CASSANDRA_CA: {e}");
        for cert in CertificateDer::pem_file_iter(&file).map_err(|e| bad(&e))? {
            roots.add(cert.map_err(|e| bad(&e))?).map_err(|e| bad(&e))?;
        }
    }
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    Ok(Arc::new(
        rustls::ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .map_err(|e| e.to_string())?
            .with_root_certificates(roots)
            .with_no_client_auth(),
    ))
}

fn runtime() -> Result<tokio::runtime::Runtime, String> {
    // A thread of its own keeps the connections alive between calls.
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .map_err(|e| e.to_string())
}

async fn connect(s: &Server) -> Result<Session, String> {
    let mut builder = SessionBuilder::new().known_nodes(&s.nodes);
    if let Some(user) = &s.user {
        builder = builder.user(user, s.password.as_deref().unwrap_or_default());
    }
    if s.tls {
        builder = builder.tls_context(Some(tls_config()?));
    }
    builder
        .build()
        .await
        .map_err(|e| format!("cannot connect to Cassandra at {}: {e}", s.nodes.join(",")))
}

fn quote(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

/// `"keyspace"."table"`, each as written or else in small letters, as CQL
/// reads a name without quotes.
fn find_table(session: &Session, s: &Server, table: &str) -> Result<String, String> {
    let (keyspace, table) = match table.split_once('.') {
        Some((k, t)) => (k, t),
        None => (
            s.keyspace
                .as_deref()
                .ok_or("name the keyspace, in the url or as `keyspace.table`")?,
            table,
        ),
    };
    let state = session.get_cluster_state();
    let pick = |name: &str, known: &dyn Fn(&str) -> bool| {
        [name.to_string(), name.to_lowercase()]
            .into_iter()
            .find(|n| known(n))
    };
    let keyspace = pick(keyspace, &|n| state.get_keyspace(n).is_some())
        .ok_or_else(|| format!("there is no keyspace `{keyspace}`"))?;
    let tables = &state
        .get_keyspace(&keyspace)
        .ok_or("the keyspace is gone")?
        .tables;
    let found = pick(table, &|n| tables.contains_key(n)).ok_or_else(|| {
        format!(
            "keyspace {keyspace} has no table `{table}`{}",
            crate::suggest::closest(table, tables.keys().map(String::as_str))
                .map(|s| format!(" (did you mean `{s}`?)"))
                .unwrap_or_default()
        )
    })?;
    Ok(format!("{}.{}", quote(&keyspace), quote(&found)))
}

fn data_type(t: &ColumnType) -> DataType {
    match t {
        ColumnType::Native(n) => match n {
            NativeType::Boolean => DataType::Boolean,
            NativeType::Int
            | NativeType::BigInt
            | NativeType::SmallInt
            | NativeType::TinyInt
            | NativeType::Counter => DataType::Integer,
            NativeType::Float | NativeType::Double => DataType::Float,
            NativeType::Date => DataType::Date,
            NativeType::Timestamp => DataType::Timestamp,
            // `decimal` and `varint` have no fixed size: kept as text.
            _ => DataType::String,
        },
        _ => DataType::String,
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn decimal_text(digits: &[u8], exponent: i32) -> Result<String, String> {
    let n = BigInt::from_signed_bytes_be(digits);
    let negative = n.sign() == num_bigint::Sign::Minus;
    let digits = n.magnitude().to_string();
    if !(-10_000..=10_000).contains(&exponent) {
        return Err("a decimal with an exponent too large to write out".into());
    }
    let sign = if negative { "-" } else { "" };
    Ok(if exponent <= 0 {
        let zeros = "0".repeat(exponent.unsigned_abs() as usize);
        if digits == "0" {
            "0".into()
        } else {
            format!("{sign}{digits}{zeros}")
        }
    } else {
        let places = exponent as usize;
        let padded = format!("{digits:0>width$}", width = places + 1);
        let (whole, part) = padded.split_at(padded.len() - places);
        format!("{sign}{whole}.{part}")
    })
}

fn date_of(days_since_1970: i64) -> Result<Date, String> {
    use chrono::Datelike;
    days_since_1970
        .checked_mul(86_400)
        .and_then(|s| chrono::DateTime::from_timestamp(s, 0))
        .and_then(|t| {
            let d = t.date_naive();
            Date::new(
                u16::try_from(d.year()).ok()?,
                d.month() as u8,
                d.day() as u8,
            )
        })
        .ok_or_else(|| "a date out of range".to_string())
}

fn timestamp_of(millis: i64) -> Result<Timestamp, String> {
    let day = millis.div_euclid(86_400_000);
    let in_day = millis.rem_euclid(86_400_000);
    let seconds = in_day / 1000;
    Ok(Timestamp {
        date: date_of(day)?,
        hour: (seconds / 3600) as u8,
        minute: (seconds / 60 % 60) as u8,
        second: (seconds % 60) as u8,
        nanos: (in_day % 1000) as u32 * 1_000_000,
    })
}

fn time_text(nanos: i64) -> String {
    let s = nanos / 1_000_000_000;
    let part = nanos % 1_000_000_000;
    let fraction = if part == 0 {
        String::new()
    } else {
        format!(".{part:09}").trim_end_matches('0').to_string()
    };
    format!("{:02}:{:02}:{:02}{fraction}", s / 3600, s / 60 % 60, s % 60)
}

fn value(v: CqlValue) -> Result<Value, String> {
    Ok(match v {
        CqlValue::Ascii(s) | CqlValue::Text(s) => Value::Text(s),
        CqlValue::Boolean(b) => Value::Bool(b),
        CqlValue::Int(i) => Value::Int(i.into()),
        CqlValue::BigInt(i) => Value::Int(i),
        CqlValue::SmallInt(i) => Value::Int(i.into()),
        CqlValue::TinyInt(i) => Value::Int(i.into()),
        CqlValue::Counter(c) => Value::Int(c.0),
        // The shortest digits of a 4-byte number, so 0.1 stays 0.1.
        CqlValue::Float(f) => Value::Float(f.to_string().parse().unwrap_or(f64::from(f))),
        CqlValue::Double(f) => Value::Float(f),
        CqlValue::Date(d) => Value::Date(date_of(i64::from(d.0) - (1 << 31))?),
        CqlValue::Timestamp(t) => Value::Timestamp(timestamp_of(t.0)?),
        CqlValue::Empty => Value::Null,
        other => match json(other)? {
            Json::String(s) => Value::Text(s),
            v => Value::Text(v.to_string()),
        },
    })
}

/// A value inside a list, set, map or user type.
fn json(v: CqlValue) -> Result<Json, String> {
    let items = |v: Vec<CqlValue>| v.into_iter().map(json).collect::<Result<Vec<_>, _>>();
    Ok(match v {
        CqlValue::Ascii(s) | CqlValue::Text(s) => Json::String(s),
        CqlValue::Boolean(b) => Json::Bool(b),
        CqlValue::Int(i) => i.into(),
        CqlValue::BigInt(i) => i.into(),
        CqlValue::SmallInt(i) => i.into(),
        CqlValue::TinyInt(i) => i.into(),
        CqlValue::Counter(c) => c.0.into(),
        CqlValue::Float(f) => Json::from(f.to_string().parse().unwrap_or(f64::from(f))),
        CqlValue::Double(f) => f.into(),
        CqlValue::Blob(b) => Json::String(hex(&b)),
        CqlValue::Decimal(d) => {
            let (digits, exponent) = d.as_signed_be_bytes_slice_and_exponent();
            Json::String(decimal_text(digits, exponent)?)
        }
        CqlValue::Varint(n) => Json::String(decimal_text(n.as_signed_bytes_be_slice(), 0)?),
        CqlValue::Date(d) => Json::String(date_of(i64::from(d.0) - (1 << 31))?.to_string()),
        CqlValue::Timestamp(t) => Json::String(Value::Timestamp(timestamp_of(t.0)?).to_string()),
        CqlValue::Time(t) => Json::String(time_text(t.0)),
        CqlValue::Uuid(u) => Json::String(u.to_string()),
        CqlValue::Timeuuid(u) => Json::String(u.as_ref().to_string()),
        CqlValue::Inet(a) => Json::String(a.to_string()),
        CqlValue::Duration(d) => {
            Json::String(format!("{}mo{}d{}ns", d.months, d.days, d.nanoseconds))
        }
        CqlValue::List(v) | CqlValue::Set(v) | CqlValue::Vector(v) => Json::Array(items(v)?),
        CqlValue::Tuple(v) => Json::Array(
            v.into_iter()
                .map(|x| x.map_or(Ok(Json::Null), json))
                .collect::<Result<_, _>>()?,
        ),
        CqlValue::Map(m) => Json::Object(
            m.into_iter()
                .map(|(k, v)| {
                    let key = match json(k)? {
                        Json::String(s) => s,
                        k => k.to_string(),
                    };
                    Ok((key, json(v)?))
                })
                .collect::<Result<_, String>>()?,
        ),
        CqlValue::UserDefinedType { fields, .. } => Json::Object(
            fields
                .into_iter()
                .map(|(n, v)| Ok((n, v.map_or(Ok(Json::Null), json)?)))
                .collect::<Result<_, String>>()?,
        ),
        CqlValue::Empty => Json::Null,
        other => return Err(format!("a value this cannot read: {other:?}")),
    })
}

async fn scan(
    o: &CassandraOptions,
    columns: &SyncSender<Result<Schema, String>>,
    rows: &SyncSender<Result<Vec<Vec<Value>>, String>>,
) -> Result<(), String> {
    let s = server(&o.url)?;
    let session = connect(&s).await?;
    if let Some(keyspace) = &s.keyspace {
        session
            .use_keyspace(keyspace, false)
            .await
            .map_err(|e| e.to_string())?;
    }
    let cql = match (&o.query, &o.table) {
        (Some(q), _) if crate::clickhouse::reads_only(q) => {
            q.trim().trim_end_matches(';').to_string()
        }
        (Some(_), _) => return Err("the query must be a SELECT".into()),
        (None, Some(t)) => format!("SELECT * FROM {}", find_table(&session, &s, t)?),
        (None, None) => return Err("`query` or `table` is missing".into()),
    };
    let pager = session
        .query_iter(cql, ())
        .await
        .map_err(|e| e.to_string())?;
    let schema = Schema::new(
        pager
            .column_specs()
            .iter()
            .map(|c| Field::new(c.name().to_string(), data_type(c.typ())))
            .collect(),
    );
    let names: Vec<String> = schema.names().map(str::to_string).collect();
    if columns.send(Ok(schema)).is_err() {
        return Ok(());
    }
    let mut stream = pager
        .rows_stream::<scylla::value::Row>()
        .map_err(|e| e.to_string())?;
    let mut batch = Vec::with_capacity(BATCH);
    while let Some(row) = stream.next().await {
        let row = row.map_err(|e| e.to_string())?;
        let values = row
            .columns
            .into_iter()
            .zip(&names)
            .map(|(v, n)| {
                v.map_or(Ok(Value::Null), value)
                    .map_err(|e| format!("column `{n}`: {e}"))
            })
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
    pub(crate) fn open(o: &CassandraOptions) -> Result<Source, String> {
        let (send_columns, columns) = sync_channel(1);
        let (send, batches) = sync_channel(2);
        let o = o.clone();
        let runtime = runtime()?;
        std::thread::spawn(move || {
            if let Err(e) = runtime.block_on(scan(&o, &send_columns, &send)) {
                // Whichever the source is waiting for.
                let _ = send_columns.send(Err(e.clone()));
                let _ = send.send(Err(e));
            }
        });
        let schema = columns
            .recv()
            .map_err(|_| "the Cassandra reader stopped".to_string())??;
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
        "Cassandra".into()
    }
}

/// The signed bytes and decimal places of a plain number.
fn exact(text: &str) -> Option<(Vec<u8>, i32)> {
    let plain = text.strip_prefix('+').unwrap_or(text);
    Value::decimal(plain)?;
    let (whole, part) = plain.split_once('.').unwrap_or((plain, ""));
    let n = BigInt::from_str(&format!("{whole}{part}")).ok()?;
    Some((n.to_signed_bytes_be(), i32::try_from(part.len()).ok()?))
}

/// A time of day in nanoseconds.
fn parse_time(text: &str) -> Option<i64> {
    let t = chrono::NaiveTime::parse_from_str(text, "%H:%M:%S%.f").ok()?;
    use chrono::Timelike;
    Some(i64::from(t.num_seconds_from_midnight()) * 1_000_000_000 + i64::from(t.nanosecond()))
}

/// Text as the column's type; `None`: the text is not one.
fn scalar(n: &NativeType, text: &str) -> Option<CqlValue> {
    Some(match n {
        NativeType::Ascii if text.is_ascii() => CqlValue::Ascii(text.to_string()),
        NativeType::Text => CqlValue::Text(text.to_string()),
        NativeType::Boolean => CqlValue::Boolean(match text.to_ascii_lowercase().as_str() {
            "true" | "1" => true,
            "false" | "0" => false,
            _ => return None,
        }),
        NativeType::Int => CqlValue::Int(text.parse().ok()?),
        NativeType::BigInt => CqlValue::BigInt(text.parse().ok()?),
        NativeType::SmallInt => CqlValue::SmallInt(text.parse().ok()?),
        NativeType::TinyInt => CqlValue::TinyInt(text.parse().ok()?),
        NativeType::Float => CqlValue::Float(text.parse().ok().filter(|f: &f32| f.is_finite())?),
        NativeType::Double => CqlValue::Double(text.parse().ok()?),
        NativeType::Decimal => {
            let (bytes, places) = exact(text)?;
            CqlValue::Decimal(CqlDecimal::from_signed_be_bytes_and_exponent(bytes, places))
        }
        NativeType::Varint => {
            let (bytes, 0) = exact(text)? else {
                return None;
            };
            CqlValue::Varint(CqlVarint::from_signed_bytes_be(bytes))
        }
        NativeType::Date => {
            let d = parse_date(text)?;
            let day = chrono::NaiveDate::from_ymd_opt(d.year.into(), d.month.into(), d.day.into())?;
            let days = day
                .signed_duration_since(chrono::NaiveDate::default())
                .num_days();
            CqlValue::Date(CqlDate(u32::try_from(days + (1 << 31)).ok()?))
        }
        NativeType::Timestamp => {
            let t = parse_timestamp(text).or_else(|| {
                parse_date(text).map(|date| Timestamp {
                    date,
                    hour: 0,
                    minute: 0,
                    second: 0,
                    nanos: 0,
                })
            })?;
            // Cassandra keeps milliseconds.
            if t.nanos % 1_000_000 != 0 {
                return None;
            }
            let at = chrono::NaiveDate::from_ymd_opt(
                t.date.year.into(),
                t.date.month.into(),
                t.date.day.into(),
            )?
            .and_hms_nano_opt(
                t.hour.into(),
                t.minute.into(),
                t.second.into(),
                t.nanos,
            )?;
            CqlValue::Timestamp(CqlTimestamp(at.and_utc().timestamp_millis()))
        }
        NativeType::Time => CqlValue::Time(CqlTime(parse_time(text)?)),
        NativeType::Uuid => CqlValue::Uuid(uuid::Uuid::parse_str(text).ok()?),
        NativeType::Timeuuid => {
            CqlValue::Timeuuid(CqlTimeuuid::from(uuid::Uuid::parse_str(text).ok()?))
        }
        NativeType::Inet => CqlValue::Inet(IpAddr::from_str(text).ok()?),
        NativeType::Blob => {
            if !text.len().is_multiple_of(2) || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
                return None;
            }
            CqlValue::Blob(
                (0..text.len())
                    .step_by(2)
                    .map(|i| u8::from_str_radix(&text[i..i + 2], 16))
                    .collect::<Result<_, _>>()
                    .ok()?,
            )
        }
        _ => return None,
    })
}

/// A list, set, map or user type from its JSON.
fn nested(t: &ColumnType, v: &Json) -> Option<CqlValue> {
    if let ColumnType::Native(n) = t {
        return match v {
            Json::String(s) => scalar(n, s),
            Json::Number(_) | Json::Bool(_) => scalar(n, &v.to_string()),
            _ => None,
        };
    }
    let items = |t: &ColumnType, v: &Json| {
        v.as_array()?
            .iter()
            .map(|x| nested(t, x))
            .collect::<Option<Vec<_>>>()
    };
    Some(match t {
        ColumnType::Collection { typ, .. } => match typ {
            CollectionType::List(t) => CqlValue::List(items(t, v)?),
            CollectionType::Set(t) => CqlValue::Set(items(t, v)?),
            CollectionType::Map(k, t) => CqlValue::Map(
                v.as_object()?
                    .iter()
                    .map(|(key, v)| Some((nested(k, &Json::String(key.clone()))?, nested(t, v)?)))
                    .collect::<Option<_>>()?,
            ),
            _ => return None,
        },
        ColumnType::Vector { typ, .. } => CqlValue::Vector(items(typ, v)?),
        ColumnType::UserDefinedType { definition, .. } => {
            let object = v.as_object()?;
            if object
                .keys()
                .any(|k| !definition.field_types.iter().any(|(n, _)| n == k))
            {
                return None;
            }
            CqlValue::UserDefinedType {
                keyspace: definition.keyspace.to_string(),
                name: definition.name.to_string(),
                fields: definition
                    .field_types
                    .iter()
                    .map(|(n, t)| {
                        let value = match object.get(n.as_ref()) {
                            None | Some(Json::Null) => None,
                            Some(v) => Some(nested(t, v)?),
                        };
                        Some((n.to_string(), value))
                    })
                    .collect::<Option<_>>()?,
            }
        }
        _ => return None,
    })
}

fn type_name(t: &ColumnType) -> String {
    match t {
        ColumnType::Native(n) => format!("{n:?}").to_lowercase(),
        ColumnType::Collection { .. } => "collection (as JSON)".into(),
        ColumnType::Vector { .. } => "vector (as a JSON list)".into(),
        ColumnType::UserDefinedType { definition, .. } => {
            format!("{} (as a JSON object)", definition.name)
        }
        _ => "tuple, which cannot be written".into(),
    }
}

/// The value to write; `None` is null.
fn encode(t: &ColumnType, text: Option<&str>) -> Result<Option<CqlValue>, String> {
    let Some(text) = text else { return Ok(None) };
    let value = match t {
        ColumnType::Native(n @ (NativeType::Text | NativeType::Ascii)) => scalar(n, text),
        _ if text.trim().is_empty() => return Ok(None),
        ColumnType::Native(n) => scalar(n, text.trim()),
        _ => serde_json::from_str::<Json>(text)
            .ok()
            .and_then(|v| nested(t, &v)),
    };
    value
        .map(Some)
        .ok_or_else(|| format!("`{text}` does not fit the type {}", type_name(t)))
}

struct Target {
    session: Arc<Session>,
    insert: scylla::statement::prepared::PreparedStatement,
    names: Vec<String>,
}

impl Target {
    fn values(&self, row: &[Option<String>]) -> Result<Vec<Option<CqlValue>>, String> {
        let types = self.insert.get_variable_col_specs();
        types
            .iter()
            .zip(row)
            .zip(&self.names)
            .map(|((c, v), n)| {
                encode(c.typ(), v.as_deref()).map_err(|e| format!("column `{n}`: {e}"))
            })
            .collect()
    }
}

async fn prepare(o: &CassandraOptions, input: &Schema) -> Result<Target, String> {
    let s = server(&o.url)?;
    let session = connect(&s).await?;
    let table = o.table.as_deref().ok_or("`table` is missing")?;
    let table = find_table(&session, &s, table)?;
    let all = session
        .prepare(format!("SELECT * FROM {table}"))
        .await
        .map_err(|e| e.to_string())?;
    let columns: Vec<String> = all
        .get_current_result_set_col_specs()
        .get()
        .iter()
        .map(|c| c.name().to_string())
        .collect();
    let names = input
        .fields
        .iter()
        .map(|f| {
            [f.name.clone(), f.name.to_lowercase()]
                .into_iter()
                .find(|n| columns.contains(n))
                .ok_or_else(|| {
                    format!(
                        "table {table} has no column `{}`{}; its columns are: {}",
                        f.name,
                        crate::suggest::closest(&f.name, columns.iter().map(String::as_str))
                            .map(|s| format!(" (did you mean `{s}`?)"))
                            .unwrap_or_default(),
                        columns.join(", ")
                    )
                })
        })
        .collect::<Result<Vec<_>, String>>()?;
    let quoted: Vec<String> = names.iter().map(|n| quote(n)).collect();
    let marks = vec!["?"; names.len()];
    let mut insert = session
        .prepare(format!(
            "INSERT INTO {table} ({}) VALUES ({})",
            quoted.join(", "),
            marks.join(", ")
        ))
        .await
        .map_err(|e| e.to_string())?;
    // Writing a row twice gives the same row, so a lost answer is retried.
    insert.set_is_idempotent(true);
    Ok(Target {
        session: Arc::new(session),
        insert,
        names,
    })
}

/// Keeps the rows until the run succeeds, then writes them.
pub(crate) struct Output {
    step: String,
    options: CassandraOptions,
    target: Option<(tokio::runtime::Runtime, Target)>,
    spool: Option<BufWriter<File>>,
    rows: u64,
}

impl Output {
    pub(crate) fn new(step: &str, options: CassandraOptions) -> Output {
        Output {
            step: step.to_string(),
            options,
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
        let runtime = runtime()?;
        let target = runtime.block_on(prepare(&self.options, input))?;
        self.target = Some((runtime, target));
        self.spool =
            Some(BufWriter::new(tempfile::tempfile().map_err(|e| {
                format!("cannot create a temporary file: {e}")
            })?));
        Ok(())
    }

    fn keep(&mut self, row: &Row) -> Result<(), String> {
        let (_, target) = self.target.as_ref().ok_or("the table was not opened")?;
        let values: Vec<Option<String>> = row
            .values
            .iter()
            .map(|v| (!matches!(v, Value::Null)).then(|| v.to_string()))
            .collect();
        // Refused now, with the row's number, not after the run.
        target.values(&values)?;
        let spool = self.spool.as_mut().ok_or("the table was not opened")?;
        let line = serde_json::to_string(&values).map_err(|e| e.to_string())?;
        writeln!(spool, "{line}").map_err(|e| format!("cannot write the temporary file: {e}"))?;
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
        let (runtime, target) = self.target.take()?;
        let spool = self.spool.take()?;
        (self.rows > 0).then(|| {
            Box::new(Upsert {
                step: self.step.clone(),
                runtime,
                target,
                spool,
                rows: self.rows,
            }) as Box<dyn Commit + Send>
        })
    }
}

struct Upsert {
    step: String,
    runtime: tokio::runtime::Runtime,
    target: Target,
    spool: BufWriter<File>,
    rows: u64,
}

/// Writes every kept row; counts those the server confirmed.
async fn send(target: &Target, file: File, written: &mut u64) -> Result<(), String> {
    let temp = |e: std::io::Error| format!("cannot read the temporary file: {e}");
    let mut lines = BufReader::new(file).lines();
    let mut running = tokio::task::JoinSet::new();
    let mut failed: Option<String> = None;
    loop {
        while failed.is_none() && running.len() < IN_FLIGHT {
            let Some(line) = lines.next() else { break };
            let row: Vec<Option<String>> = serde_json::from_str(&line.map_err(temp)?)
                .map_err(|_| "a damaged temporary file")?;
            let values = target.values(&row)?;
            let session = Arc::clone(&target.session);
            let insert = target.insert.clone();
            running.spawn(async move {
                session
                    .execute_unpaged(&insert, values)
                    .await
                    .map(|_| ())
                    .map_err(|e| e.to_string())
            });
        }
        let Some(done) = running.join_next().await else {
            break;
        };
        match done.map_err(|e| e.to_string()).and_then(|r| r) {
            Ok(()) => *written += 1,
            Err(e) => failed = failed.or(Some(e)),
        }
    }
    failed.map_or(Ok(()), Err)
}

impl Commit for Upsert {
    fn commit(self: Box<Self>) -> Result<(), String> {
        let Upsert {
            step,
            runtime,
            target,
            spool,
            rows,
        } = *self;
        let mut file = spool
            .into_inner()
            .map_err(|e| format!("step `{step}`: cannot write the temporary file: {e}"))?;
        file.rewind()
            .map_err(|e| format!("step `{step}`: cannot read the temporary file: {e}"))?;
        let mut written = 0;
        runtime
            .block_on(send(&target, file, &mut written))
            .map_err(|e| {
                format!(
                    "step `{step}`: {e}. {written} of {rows} rows were written; running again writes them again by primary key"
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn url_parts() {
        let s = server("cassandra://me:p%40ss@a,b:9043/ks").unwrap();
        assert_eq!(s.nodes, ["a:9042", "b:9043"]);
        assert_eq!(s.password.as_deref(), Some("p@ss"));
        assert_eq!(s.keyspace.as_deref(), Some("ks"));
        let e = server("cassandra://me:secret@/ks").unwrap_err();
        assert!(!e.contains("secret"), "{e}");
    }

    #[test]
    fn decimals_keep_every_digit() {
        for text in [
            "0",
            "-0.05",
            "123456789012345678901234567890.123456789",
            "-7",
        ] {
            let (bytes, places) = exact(text).unwrap();
            assert_eq!(decimal_text(&bytes, places).unwrap(), text);
        }
        assert_eq!(decimal_text(&[5], -3).unwrap(), "5000");
    }
}
