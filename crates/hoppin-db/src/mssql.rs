//! Microsoft SQL Server (2016 or later, and Azure SQL) through `tiberius`.
//!
//! URL: `sqlserver://user:password@host:1433/database` (`mssql://` also
//! works). Query options: `encrypt=true|false|off` (default: encrypt when
//! the server supports it), `trust_server_certificate=true` (needed for the
//! self-signed certificate of a fresh SQL Server or a Docker image),
//! `instance=NAME`, `app=NAME`.
//!
//! Text goes to the server as Unicode (`N'...'`, `nvarchar` parameters), so
//! Japanese, Chinese and Korean text reaches `nvarchar` columns intact;
//! `hoppin db check` warns about `varchar` columns whose collation cannot
//! hold it.

use futures_util::TryStreamExt;
use hoppin_core::data::Value;
use tiberius::{AuthMethod, Client, ColumnData, Config, EncryptionLevel, FromSql, Query};
use tokio::net::TcpStream;
use tokio_util::compat::{Compat, TokioAsyncWriteCompatExt};

use crate::DbError;

pub(crate) type MsClient = Client<Compat<TcpStream>>;

impl From<tiberius::error::Error> for DbError {
    fn from(e: tiberius::error::Error) -> Self {
        DbError(match e {
            tiberius::error::Error::Server(t) => t.message().to_string(),
            other => other.to_string(),
        })
    }
}

fn decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && i + 2 < b.len()
            && let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16)
        {
            out.push(v);
            i += 3;
            continue;
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The `tiberius` settings for a `sqlserver://` URL.
pub(crate) fn config(url: &str) -> Result<Config, DbError> {
    let rest = url.split_once("://").map(|x| x.1).ok_or_else(|| {
        DbError("expected sqlserver://user:password@host:1433/database".to_string())
    })?;
    let (main, query) = rest.split_once('?').unwrap_or((rest, ""));
    let (auth, hostpart) = match main.rsplit_once('@') {
        Some((a, h)) => (Some(a), h),
        None => (None, main),
    };
    let (hostport, database) = match hostpart.split_once('/') {
        Some((h, d)) => (h, Some(d)),
        None => (hostpart, None),
    };
    let mut c = Config::new();
    let (host, port) = match hostport.rsplit_once(':') {
        Some((h, p)) => (
            h,
            Some(p.parse::<u16>().map_err(|_| {
                DbError(format!(
                    "port `{p}` is not a number (SQL Server listens on 1433)"
                ))
            })?),
        ),
        None => (hostport, None),
    };
    if host.is_empty() {
        return Err(DbError(
            "no host; for example sqlserver://sa:password@localhost:1433/sales".to_string(),
        ));
    }
    c.host(decode(host));
    if let Some(p) = port {
        c.port(p);
    }
    if let Some(d) = database.filter(|d| !d.is_empty()) {
        c.database(decode(d));
    }
    match auth {
        Some(a) => {
            let (user, pass) = a.split_once(':').unwrap_or((a, ""));
            c.authentication(AuthMethod::sql_server(decode(user), decode(pass)));
        }
        None => {
            return Err(DbError(format!(
                "no user; for example sqlserver://sa:${{MSSQL_PASSWORD}}@{hostport}/sales (Windows sign-in is not supported)"
            )));
        }
    }
    c.application_name("hoppin");
    for kv in query.split('&').filter(|s| !s.is_empty()) {
        let (k, v) = kv.split_once('=').unwrap_or((kv, "true"));
        let on = matches!(v.to_ascii_lowercase().as_str(), "true" | "yes" | "1" | "on");
        match k.to_ascii_lowercase().replace('-', "_").as_str() {
            "trust_server_certificate" | "trustservercertificate" => {
                if on {
                    c.trust_cert();
                }
            }
            "encrypt" => c.encryption(match v.to_ascii_lowercase().as_str() {
                "off" => EncryptionLevel::Off,
                _ if on => EncryptionLevel::Required,
                _ => EncryptionLevel::NotSupported,
            }),
            "instance" => c.instance_name(decode(v)),
            "app" | "application_name" => c.application_name(decode(v)),
            other => {
                return Err(DbError(format!(
                    "unknown option `{other}` (options: encrypt, trust_server_certificate, instance, app)"
                )));
            }
        }
    }
    Ok(c)
}

pub(crate) async fn connect(url: &str) -> Result<MsClient, DbError> {
    let c = config(url)?;
    let tcp = TcpStream::connect(c.get_addr())
        .await
        .map_err(|e| DbError(format!("cannot connect ({e})")))?;
    tcp.set_nodelay(true).ok();
    let mut client = Client::connect(c, tcp.compat_write()).await.map_err(|e| {
        let msg = DbError::from(e).0;
        let hint = if msg.contains("certificate") || msg.contains("Certificate") {
            " (a server with a self-signed certificate needs ?trust_server_certificate=true)"
        } else {
            ""
        };
        DbError(format!("{msg}{hint}"))
    })?;
    // A failed statement inside a transaction rolls the whole transaction
    // back, as on the other databases.
    run(
        &mut client,
        "SET XACT_ABORT ON; SET ANSI_NULLS ON; SET QUOTED_IDENTIFIER ON",
    )
    .await?;
    Ok(client)
}

pub(crate) async fn run(c: &mut MsClient, sql: &str) -> Result<(), DbError> {
    c.simple_query(sql).await?.into_results().await?;
    Ok(())
}

/// Run statements (not transaction control) and count the rows changed.
pub(crate) async fn run_count(c: &mut MsClient, sql: &str) -> Result<u64, DbError> {
    Ok(c.execute(sql, &[]).await?.total())
}

/// Every row of every result, as text.
pub(crate) async fn query_texts(
    c: &mut MsClient,
    sql: &str,
) -> Result<Vec<Vec<Option<String>>>, DbError> {
    let results = c.simple_query(sql).await?.into_results().await?;
    Ok(results
        .into_iter()
        .flatten()
        .map(|r| r.into_iter().map(|d| text(&d)).collect())
        .collect())
}

/// Rows streamed one at a time: values as text (`None`: NULL).
pub(crate) async fn for_each_row(
    c: &mut MsClient,
    sql: &str,
    mut f: impl FnMut(Vec<Option<String>>) -> Result<(), DbError>,
) -> Result<(), DbError> {
    let mut rows = c.simple_query(sql).await?.into_row_stream();
    while let Some(r) = rows.try_next().await? {
        f(r.into_iter().map(|d| text(&d)).collect())?;
    }
    Ok(())
}

/// Name and type (`decimal(12,2)`, `nvarchar(50)`) of each column of a
/// query's result, without running it.
pub(crate) async fn describe(
    c: &mut MsClient,
    sql: &str,
) -> Result<Vec<(String, String)>, DbError> {
    let q = format!(
        "EXEC sp_describe_first_result_set @tsql = {}",
        hoppin_core::sql::Dialect::SqlServer.quote_str(sql)
    );
    let rows = c.simple_query(q).await?.into_first_result().await?;
    Ok(rows
        .iter()
        .filter(|r| r.get::<bool, _>("is_hidden") != Some(true))
        .map(|r| {
            (
                r.get::<&str, _>("name").unwrap_or("").to_string(),
                r.get::<&str, _>("system_type_name")
                    .unwrap_or("")
                    .to_string(),
            )
        })
        .collect())
}

/// Exact decimal text of `value / 10^scale`.
fn decimal_text(value: i128, scale: u8) -> String {
    let neg = value < 0;
    let digits = value.unsigned_abs().to_string();
    let s = scale as usize;
    let body = if s == 0 {
        digits
    } else if digits.len() > s {
        format!(
            "{}.{}",
            &digits[..digits.len() - s],
            &digits[digits.len() - s..]
        )
    } else {
        format!("0.{}{}", "0".repeat(s - digits.len()), digits)
    };
    if neg { format!("-{body}") } else { body }
}

/// A value's text, in the form the other databases give (ISO dates,
/// `true` / `false`, exact decimals).
fn text(d: &ColumnData<'static>) -> Option<String> {
    Some(match d {
        ColumnData::U8(v) => v.as_ref()?.to_string(),
        ColumnData::I16(v) => v.as_ref()?.to_string(),
        ColumnData::I32(v) => v.as_ref()?.to_string(),
        ColumnData::I64(v) => v.as_ref()?.to_string(),
        ColumnData::F32(v) => v.as_ref()?.to_string(),
        ColumnData::F64(v) => v.as_ref()?.to_string(),
        ColumnData::Bit(v) => v.as_ref()?.to_string(),
        ColumnData::String(v) => v.as_ref()?.to_string(),
        ColumnData::Guid(v) => v.as_ref()?.to_string().to_uppercase(),
        ColumnData::Binary(v) => {
            let b = v.as_ref()?;
            format!(
                "0x{}",
                b.iter().map(|x| format!("{x:02X}")).collect::<String>()
            )
        }
        ColumnData::Numeric(v) => {
            let n = v.as_ref()?;
            decimal_text(n.value(), n.scale())
        }
        ColumnData::Xml(v) => v.as_ref()?.to_string(),
        ColumnData::Date(v) => {
            v.as_ref()?;
            chrono::NaiveDate::from_sql(d)
                .ok()??
                .format("%Y-%m-%d")
                .to_string()
        }
        ColumnData::Time(v) => {
            v.as_ref()?;
            chrono::NaiveTime::from_sql(d)
                .ok()??
                .format("%H:%M:%S%.f")
                .to_string()
        }
        ColumnData::DateTime(v) => {
            v.as_ref()?;
            timestamp(chrono::NaiveDateTime::from_sql(d).ok()??)
        }
        ColumnData::SmallDateTime(v) => {
            v.as_ref()?;
            timestamp(chrono::NaiveDateTime::from_sql(d).ok()??)
        }
        ColumnData::DateTime2(v) => {
            v.as_ref()?;
            timestamp(chrono::NaiveDateTime::from_sql(d).ok()??)
        }
        ColumnData::DateTimeOffset(v) => {
            v.as_ref()?;
            chrono::DateTime::<chrono::FixedOffset>::from_sql(d)
                .ok()??
                .format("%Y-%m-%d %H:%M:%S%.f%:z")
                .to_string()
        }
    })
}

fn timestamp(t: chrono::NaiveDateTime) -> String {
    t.format("%Y-%m-%d %H:%M:%S%.f").to_string()
}

/// Rows sent in one `INSERT ... SELECT ... FROM OPENJSON(...)`.
pub(crate) const ROWS_PER_INSERT: usize = 20_000;

/// Adds `rows`: each batch goes as one JSON text parameter (an array of
/// rows, each an array of texts) that the server reads with `OPENJSON`,
/// converting every value to its column's type as for an `INSERT` (a value
/// that does not fit is an error). One statement per 20,000 rows instead of
/// one per few hundred keeps large loads fast.
pub(crate) async fn insert_rows(
    c: &mut MsClient,
    table: &str,
    cols: &str,
    columns: usize,
    rows: &[Vec<Value>],
) -> Result<(), DbError> {
    let picks: Vec<String> = (0..columns).map(|i| format!("c{i}")).collect();
    let with: Vec<String> = (0..columns)
        .map(|i| format!("c{i} NVARCHAR(MAX) '$[{i}]'"))
        .collect();
    let sql = format!(
        "INSERT INTO {table} ({cols})\n  SELECT {} FROM OPENJSON(@P1)\n  WITH ({})",
        picks.join(", "),
        with.join(", ")
    );
    for chunk in rows.chunks(ROWS_PER_INSERT) {
        let json = serde_json::Value::Array(
            chunk
                .iter()
                .map(|row| {
                    serde_json::Value::Array(
                        row.iter()
                            .map(|v| match crate::value::to_mysql_text(v) {
                                Some(t) => serde_json::Value::String(t),
                                None => serde_json::Value::Null,
                            })
                            .collect(),
                    )
                })
                .collect(),
        )
        .to_string();
        let mut q = Query::new(sql.as_str());
        q.bind(json);
        q.execute(c).await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decimals() {
        assert_eq!(decimal_text(123450, 2), "1234.50");
        assert_eq!(decimal_text(-5, 2), "-0.05");
        assert_eq!(decimal_text(7, 0), "7");
        assert_eq!(decimal_text(-123, 3), "-0.123");
    }

    #[test]
    fn urls() {
        assert!(
            config("sqlserver://sa:p%40ss@db.example:1433/売上?trust_server_certificate=true")
                .is_ok()
        );
        let e = config("sqlserver://db.example/x").unwrap_err().0;
        assert!(e.contains("no user"), "{e}");
        let e = config("sqlserver://sa:x@db:14x3/x").unwrap_err().0;
        assert!(e.contains("port"), "{e}");
        let e = config("sqlserver://sa:x@db/x?trust=1").unwrap_err().0;
        assert!(e.contains("unknown option `trust`"), "{e}");
        assert!(!e.contains(":x@"), "{e}");
    }
}
