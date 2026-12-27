//! PostgreSQL / MySQL / MariaDB connector for Hoppin.
//!
//! * **Destination**: [`Db`] implements [`hoppin_core::sql::Session`], so the
//!   period replace and append plans from [`hoppin_core::sql`] run on it with
//!   [`hoppin_core::sql::run_plan`].
//! * **Source**: [`Db::copy_query`] streams a table or query into any
//!   [`RecordSink`] (CSV file, another database, ...).
//! * **CJK checks**: [`Db::check`] reports settings that lose or confuse
//!   Japanese, Chinese and Korean text (non-UTF-8 encodings, MySQL `utf8mb3`
//!   columns that cannot hold 𠮷 or emoji, collations that treat ハ and パ as
//!   equal, non-InnoDB tables that cannot roll back).
//!
//! Every session is set up for safe CJK loads: UTF-8 / `utf8mb4` on the
//! wire, standard string literals, and MySQL strict mode so a value that
//! does not fit is an error instead of being silently cut.

mod check;
mod create;
mod lite;
mod mssql;
mod oracle;
mod value;

use std::fmt;

use futures_util::TryStreamExt;
use hoppin_core::data::{DataError, DataType, Field, RecordSink, Row, Schema, Value};
use hoppin_core::sql::{ColumnType, Dialect, Session};
use sqlx::{
    AssertSqlSafe, Column, Connection, Executor, MySqlConnection, PgConnection, Row as _,
    SqlSafeStr, SqliteConnection, Statement, TypeInfo, ValueRef,
};

pub use check::{Finding, Level};
pub use create::{ColumnDef, create_table};

/// Error from the database or the driver.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DbError(pub String);

impl fmt::Display for DbError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for DbError {}

impl From<sqlx::Error> for DbError {
    fn from(e: sqlx::Error) -> Self {
        let text = e.to_string();
        let postgres = matches!(&e, sqlx::Error::Database(d)
            if d.try_downcast_ref::<sqlx::postgres::PgDatabaseError>().is_some());
        DbError(if postgres {
            without_server_line(text)
        } else {
            text
        })
    }
}

/// PostgreSQL ends its messages with the line of its own source code that
/// raised them (`at line 666`), which reads as a line of the data.
fn without_server_line(mut text: String) -> String {
    if let Some(at) = text.rfind(" at line ")
        && text[at + 9..].bytes().all(|b| b.is_ascii_digit())
    {
        text.truncate(at);
    }
    text
}

enum Conn {
    Pg(PgConnection),
    My(MySqlConnection),
    Lite(SqliteConnection),
    Ms(Box<mssql::MsClient>),
    Ora(Box<oracle::OraConn>),
}

/// An open database connection.
pub struct Db {
    conn: Conn,
    dialect: Dialect,
    version: String,
    /// CockroachDB, reached with the PostgreSQL protocol: its tables without
    /// a primary key carry a hidden `rowid` column.
    cockroach: bool,
    /// SQLite: the file, read directly by [`Db::copy_query`].
    lite: Option<std::path::PathBuf>,
    /// SQLite: [`lite::takes_numbers`] for the last table and columns loaded,
    /// so that only the first batch waits for it. Forgotten when a statement
    /// may have changed a table.
    numbers: Option<(String, Vec<String>, Vec<bool>)>,
    /// Which of the last loaded table's columns are binary or `BIT`.
    raw: Option<(String, Vec<String>, Vec<value::Raw>)>,
}

/// Which database a URL points to, from its scheme.
///
/// `mysql://` may turn out to be MariaDB; [`Db::dialect`] tells after
/// connecting.
pub fn dialect_of_url(url: &str) -> Option<Dialect> {
    let scheme = url.split_once(':')?.0.to_ascii_lowercase();
    match scheme.as_str() {
        "postgres" | "postgresql" | "cockroachdb" | "yugabytedb" => Some(Dialect::Postgres),
        "mysql" | "tidb" => Some(Dialect::MySql),
        "mariadb" => Some(Dialect::MariaDb),
        "sqlite" => Some(Dialect::Sqlite),
        "sqlserver" | "mssql" => Some(Dialect::SqlServer),
        "oracle" => Some(Dialect::Oracle),
        _ => None,
    }
}

/// `url` with the password replaced by `***`, for messages and logs.
pub fn redact_url(url: &str) -> String {
    let Some((scheme, rest)) = url.split_once("://") else {
        return url.to_string();
    };
    let (auth, host) = match rest.rsplit_once('@') {
        Some(x) => x,
        None => return url.to_string(),
    };
    match auth.split_once(':') {
        Some((user, _)) => format!("{scheme}://{user}:***@{host}"),
        None => url.to_string(),
    }
}

async fn run(conn: &mut Conn, sql: &str) -> Result<(), DbError> {
    if let Conn::Ms(c) = conn {
        return mssql::run(c, sql).await;
    }
    run_count(conn, sql).await.map(|_| ())
}

/// Run statements; the number of rows they changed (as the driver tells).
async fn run_count(conn: &mut Conn, sql: &str) -> Result<u64, DbError> {
    let q = sqlx::raw_sql(AssertSqlSafe(sql.to_string()));
    match conn {
        Conn::Pg(c) => q.execute(c).await.map(|r| r.rows_affected()),
        Conn::My(c) => q.execute(c).await.map(|r| r.rows_affected()),
        Conn::Lite(c) => q.execute(c).await.map(|r| r.rows_affected()),
        Conn::Ms(c) => return mssql::run_count(c, sql).await,
        Conn::Ora(c) => return c.run(sql),
    }
    .map_err(DbError::from)
}

/// Decodes the `%XX` escapes of a connection URL part.
fn percent_decode(s: &str) -> String {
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

/// First column of every row, as text (simple / text protocol).
/// SQL Server error 1205: this session was chosen as a deadlock victim.
fn is_deadlock_victim(e: &DbError) -> bool {
    e.0.contains("chosen as the deadlock victim")
}

async fn query_texts(conn: &mut Conn, sql: &str) -> Result<Vec<Vec<Option<String>>>, DbError> {
    let q = sqlx::raw_sql(AssertSqlSafe(sql.to_string()));
    Ok(match conn {
        Conn::Ms(c) => mssql::query_texts(c, sql).await?,
        Conn::Ora(c) => c.query_texts(sql)?,
        Conn::Pg(c) => q
            .fetch_all(c)
            .await?
            .iter()
            .map(|r| {
                (0..r.len())
                    .map(|i| r.try_get_unchecked::<Option<String>, _>(i))
                    .collect::<Result<Vec<_>, _>>()
            })
            .collect::<Result<_, _>>()?,
        Conn::Lite(c) => q
            .fetch_all(c)
            .await?
            .iter()
            .map(|r| {
                (0..r.len())
                    .map(|i| r.try_get_unchecked::<Option<String>, _>(i))
                    .collect::<Result<Vec<_>, _>>()
            })
            .collect::<Result<_, _>>()?,
        Conn::My(c) => q
            .fetch_all(c)
            .await?
            .iter()
            .map(|r| {
                (0..r.len())
                    .map(|i| {
                        r.try_get_unchecked::<Option<Vec<u8>>, _>(i)
                            .map(|v| v.map(|b| String::from_utf8_lossy(&b).into_owned()))
                    })
                    .collect::<Result<Vec<_>, _>>()
            })
            .collect::<Result<_, _>>()?,
    })
}

/// How long a server has to answer a new connection. A network that drops
/// packets would otherwise leave the run waiting for good.
const CONNECT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);

async fn answered<T, E: Into<DbError>>(
    connecting: impl std::future::Future<Output = Result<T, E>>,
) -> Result<T, DbError> {
    answered_within(CONNECT_TIMEOUT, connecting).await
}

async fn answered_within<T, E: Into<DbError>>(
    limit: std::time::Duration,
    connecting: impl std::future::Future<Output = Result<T, E>>,
) -> Result<T, DbError> {
    match tokio::time::timeout(limit, connecting).await {
        Ok(r) => r.map_err(Into::into),
        Err(_) => Err(DbError(format!(
            "the server did not answer within {} seconds",
            limit.as_secs()
        ))),
    }
}

impl Db {
    /// Connect with a URL: `postgres://user:pass@host:5432/db`,
    /// `mysql://user:pass@host:3306/db`, `mariadb://...` (same as `mysql://`).
    pub async fn connect(url: &str) -> Result<Db, DbError> {
        let dialect = dialect_of_url(url).ok_or_else(|| {
            DbError(format!(
                "unsupported database URL {}: use postgres://, mysql://, mariadb://, sqlserver://, oracle://, sqlite:, cockroachdb://, yugabytedb:// or tidb://",
                redact_url(url)
            ))
        })?;
        let mut db = if dialect == Dialect::Oracle {
            let c = oracle::connect(url)?;
            let version = c.version();
            return Ok(Db {
                conn: Conn::Ora(Box::new(c)),
                dialect,
                version,
                lite: None,
                numbers: None,
                raw: None,
                cockroach: false,
            });
        } else if dialect == Dialect::SqlServer {
            Db {
                conn: Conn::Ms(Box::new(answered(mssql::connect(url)).await?)),
                dialect,
                version: String::new(),
                lite: None,
                numbers: None,
                raw: None,
                cockroach: false,
            }
        } else if dialect == Dialect::Sqlite {
            Db {
                conn: Conn::Lite(SqliteConnection::connect(url).await?),
                dialect,
                version: String::new(),
                lite: lite::file_of(url),
                numbers: None,
                raw: None,
                cockroach: false,
            }
        } else if dialect == Dialect::Postgres {
            // CockroachDB and YugabyteDB speak PostgreSQL.
            let url = match url.split_once("://") {
                Some((_, rest)) => format!("postgres://{rest}"),
                None => url.to_string(),
            };
            let conn = answered(PgConnection::connect(&url)).await?;
            let mut db = Db {
                conn: Conn::Pg(conn),
                dialect,
                version: String::new(),
                lite: None,
                numbers: None,
                raw: None,
                cockroach: false,
            };
            let full = query_texts(&mut db.conn, "SELECT version()").await?;
            db.cockroach = full
                .first()
                .and_then(|r| r.first().cloned().flatten())
                .is_some_and(|v| v.starts_with("CockroachDB"));
            if db.cockroach {
                // Loads are checked in temporary stage tables.
                run(&mut db.conn, "SET experimental_enable_temp_tables = 'on'").await?;
            }
            // UTF-8 on the wire whatever the server default is; literals
            // where only `'` is special (as Dialect::Postgres quotes them);
            // ISO dates for the text values read back.
            run(
                &mut db.conn,
                "SET client_encoding = 'UTF8'; \
                 SET standard_conforming_strings = on; \
                 SET DateStyle = 'ISO, YMD'",
            )
            .await?;
            db
        } else {
            let url = match url.split_once("://") {
                Some((_, rest)) => format!("mysql://{rest}"),
                None => url.to_string(),
            };
            // sqlx sends `SET NAMES utf8mb4` on connect.
            let conn = answered(MySqlConnection::connect(&url)).await?;
            let mut db = Db {
                conn: Conn::My(conn),
                dialect,
                version: String::new(),
                lite: None,
                numbers: None,
                raw: None,
                cockroach: false,
            };
            db.set_mysql_mode().await?;
            db
        };
        let v = query_texts(
            &mut db.conn,
            if dialect == Dialect::Postgres {
                "SHOW server_version"
            } else if dialect == Dialect::Sqlite {
                "SELECT sqlite_version()"
            } else if dialect == Dialect::SqlServer {
                "SELECT CAST(SERVERPROPERTY('ProductVersion') AS NVARCHAR(128)) + N' ' + CAST(SERVERPROPERTY('Edition') AS NVARCHAR(128))"
            } else {
                "SELECT VERSION()"
            },
        )
        .await?;
        db.version = v
            .first()
            .and_then(|r| r.first().cloned().flatten())
            .unwrap_or_default();
        if db.dialect.is_mysql_family() {
            db.dialect = if db.version.contains("MariaDB") {
                Dialect::MariaDb
            } else {
                Dialect::MySql
            };
        }
        Ok(db)
    }

    /// Strict mode (an over-long or invalid value is an error, not a silent
    /// cut) and backslash escapes in literals (as `Dialect::MySql` quotes).
    async fn set_mysql_mode(&mut self) -> Result<(), DbError> {
        let rows = query_texts(&mut self.conn, "SELECT @@SESSION.sql_mode").await?;
        let current = rows
            .first()
            .and_then(|r| r.first().cloned().flatten())
            .unwrap_or_default();
        let mut modes: Vec<&str> = current
            .split(',')
            .filter(|m| !m.is_empty() && *m != "NO_BACKSLASH_ESCAPES")
            .collect();
        for m in ["STRICT_ALL_TABLES", "STRICT_TRANS_TABLES"] {
            if !modes.contains(&m) {
                modes.push(m);
            }
        }
        let sql = format!(
            "SET SESSION sql_mode = {}",
            Dialect::MySql.quote_str(&modes.join(","))
        );
        run(&mut self.conn, &sql).await
    }

    /// The database family (MySQL and MariaDB are told apart by version).
    pub fn dialect(&self) -> Dialect {
        self.dialect
    }

    /// Server version string, e.g. `17.2 (Debian ...)` or `11.8.2-MariaDB`.
    pub fn version(&self) -> &str {
        &self.version
    }

    /// Run statements (several may be separated by `;`).
    pub async fn execute(&mut self, sql: &str) -> Result<(), DbError> {
        self.numbers = None;
        self.raw = None;
        run(&mut self.conn, sql).await
    }

    /// Run statements and return how many rows they changed.
    pub async fn execute_count(&mut self, sql: &str) -> Result<u64, DbError> {
        self.numbers = None;
        self.raw = None;
        run_count(&mut self.conn, sql).await
    }

    /// Rows of a query, every value as text (NULL = `None`).
    pub async fn query_text(&mut self, sql: &str) -> Result<Vec<Vec<Option<String>>>, DbError> {
        query_texts(&mut self.conn, sql).await
    }

    /// A read of the catalog (columns, keys). SQL Server can pick such a read
    /// as the victim of a deadlock with DDL running at the same time on other
    /// connections ("Rerun the transaction"); it is retried a few times.
    async fn query_catalog(&mut self, sql: &str) -> Result<Vec<Vec<Option<String>>>, DbError> {
        let mut attempt = 0;
        loop {
            match query_texts(&mut self.conn, sql).await {
                Err(e) if attempt < 4 && is_deadlock_victim(&e) => {
                    attempt += 1;
                    tokio::time::sleep(std::time::Duration::from_millis(50 << attempt)).await;
                }
                other => return other,
            }
        }
    }

    /// The result columns of `sql` that are Oracle timestamps with a time
    /// zone, which are read as text with their offset (none elsewhere).
    pub fn zoned_columns(&mut self, sql: &str) -> Result<Vec<String>, DbError> {
        match &mut self.conn {
            Conn::Ora(c) => c.zoned_columns(sql),
            _ => Ok(Vec::new()),
        }
    }

    /// The result columns of `sql` that are single-precision floats on
    /// PostgreSQL, MySQL or MariaDB. These compare as doubles with a number
    /// literal, so `r > 0.3` also matches the 0.3 that was just read.
    pub async fn single_float_columns(&mut self, sql: &str) -> Result<Vec<String>, DbError> {
        let sql = AssertSqlSafe(sql.to_string()).into_sql_str();
        let named =
            |name: &str, kind: &str| matches!(kind, "FLOAT4" | "FLOAT").then(|| name.to_owned());
        Ok(match &mut self.conn {
            Conn::Pg(c) => c
                .prepare(sql)
                .await?
                .columns()
                .iter()
                .filter_map(|col| named(col.name(), col.type_info().name()))
                .collect(),
            Conn::My(c) => c
                .prepare(sql)
                .await?
                .columns()
                .iter()
                .filter_map(|col| named(col.name(), col.type_info().name()))
                .collect(),
            _ => Vec::new(),
        })
    }

    /// A single-precision column as the number it was read as, to compare it
    /// with a saved value (see [`Db::single_float_columns`]).
    pub fn as_read(&self, quoted: &str) -> String {
        match self.dialect {
            Dialect::Postgres => format!("{quoted}::text::numeric"),
            _ => format!("CAST(CAST({quoted} AS CHAR) AS DECIMAL(65,30))"),
        }
    }

    /// Column names and types of a query's result, without running it.
    pub async fn describe(&mut self, sql: &str) -> Result<Schema, DbError> {
        if let Conn::Ms(c) = &mut self.conn {
            let cols = mssql::describe(c, sql).await?;
            return Ok(Schema::new(
                cols.into_iter()
                    .map(|(n, t)| Field::new(n, value::data_type(Dialect::SqlServer, &t)))
                    .collect(),
            ));
        }
        if let Conn::Ora(c) = &mut self.conn {
            let cols = c.describe(sql)?;
            return Ok(Schema::new(
                cols.into_iter()
                    .map(|(n, t)| Field::new(n, value::data_type(Dialect::Oracle, &t)))
                    .collect(),
            ));
        }
        let sql = AssertSqlSafe(sql.to_string()).into_sql_str();
        let fields = match &mut self.conn {
            Conn::Pg(c) => c
                .prepare(sql.clone())
                .await?
                .columns()
                .iter()
                .map(|col| {
                    Field::new(
                        col.name(),
                        value::data_type(Dialect::Postgres, col.type_info().name()),
                    )
                })
                .collect(),
            Conn::My(c) => c
                .prepare(sql.clone())
                .await?
                .columns()
                .iter()
                .map(|col| {
                    Field::new(
                        col.name(),
                        value::data_type(Dialect::MySql, col.type_info().name()),
                    )
                })
                .collect(),
            Conn::Lite(c) => c
                .prepare(sql.clone())
                .await?
                .columns()
                .iter()
                .map(|col| {
                    Field::new(
                        col.name(),
                        value::data_type(Dialect::Sqlite, col.type_info().name()),
                    )
                })
                .collect(),
            Conn::Ms(_) | Conn::Ora(_) => unreachable!("handled above"),
        };
        Ok(Schema::new(fields))
    }

    /// Which result columns are binary or `BIT`, for MySQL (other
    /// databases give text that says so already, or their reader does).
    async fn raw_results(&mut self, sql: &str, columns: usize) -> Result<Vec<value::Raw>, DbError> {
        let Conn::My(c) = &mut self.conn else {
            return Ok(vec![value::Raw::Plain; columns]);
        };
        let sql = AssertSqlSafe(sql.to_string()).into_sql_str();
        Ok(c.prepare(sql)
            .await?
            .columns()
            .iter()
            .map(|col| {
                let info = col.type_info();
                match info.name() {
                    "BIT" => value::Raw::Bit,
                    // The collation tells a binary column from a text one
                    // with a `_bin` collation; only `Debug` shows it.
                    "BINARY" | "VARBINARY" | "TINYBLOB" | "BLOB" | "MEDIUMBLOB" | "LONGBLOB"
                        if format!("{info:?}").contains("Collation(63)") =>
                    {
                        value::Raw::Binary
                    }
                    "GEOMETRY" => value::Raw::Binary,
                    _ => value::Raw::Plain,
                }
            })
            .collect())
    }

    /// Which of `columns` of `table` (quoted) are binary or `BIT`.
    async fn raw_columns(
        &mut self,
        table: &str,
        columns: &[String],
    ) -> Result<Vec<value::Raw>, DbError> {
        if let Some((t, c, r)) = &self.raw
            && t == table
            && c == columns
        {
            return Ok(r.clone());
        }
        // These read temporary tables too, unlike the catalog views.
        let (sql, name_at, type_at) = match self.dialect {
            Dialect::Postgres => (
                format!(
                    "SELECT a.attname::text, t.typname::text FROM pg_attribute a \
                     JOIN pg_type t ON t.oid = a.atttypid WHERE a.attrelid = {}::regclass \
                     AND a.attnum > 0 AND NOT a.attisdropped",
                    self.dialect.quote_str(table)
                ),
                0,
                1,
            ),
            Dialect::MySql | Dialect::MariaDb => (format!("SHOW COLUMNS FROM {table}"), 0, 1),
            Dialect::Sqlite => (format!("PRAGMA table_info({table})"), 1, 2),
            // Their loaders convert the text with the column's type.
            _ => return Ok(vec![value::Raw::Plain; columns.len()]),
        };
        let rows = query_texts(&mut self.conn, &sql).await?;
        let found: Vec<value::Raw> = columns
            .iter()
            .map(|column| {
                rows.iter()
                    .find(|r| {
                        r.get(name_at)
                            .and_then(|n| n.as_deref())
                            .is_some_and(|n| n.eq_ignore_ascii_case(column))
                    })
                    .and_then(|r| r.get(type_at)?.as_deref())
                    .map_or(value::Raw::Plain, |declared| {
                        // MySQL's geometry types are bytes there; PostgreSQL
                        // has its own `point` and `polygon`, written as text.
                        if matches!(self.dialect, Dialect::MySql | Dialect::MariaDb)
                            && is_geometry(declared)
                        {
                            value::Raw::Binary
                        } else {
                            value::Raw::of_declared(declared)
                        }
                    })
            })
            .collect();
        self.raw = Some((table.to_owned(), columns.to_vec(), found.clone()));
        Ok(found)
    }

    /// `SELECT * FROM table` for [`Db::copy_query`]; the name may be
    /// qualified (`schema.table`, `db.table`) and is quoted part by part.
    pub fn select_all(&self, table: &str) -> String {
        format!("SELECT * FROM {}", self.dialect.quote_name(table))
    }

    /// Stream the result of `sql` into `sink`, row by row (bounded memory).
    ///
    /// Values keep their exact form: `NUMERIC` / `DECIMAL` stay
    /// [`Value::Decimal`] digits, dates become [`Value::Date`] /
    /// [`Value::Timestamp`], and other types are passed as text. Returns
    /// the rows written and the rows the sink rejected.
    pub async fn copy_query(
        &mut self,
        sql: &str,
        sink: &mut dyn RecordSink,
    ) -> Result<CopyReport, DbError> {
        let schema = self.describe(sql).await?;
        let types: Vec<_> = schema.fields.iter().map(|f| f.ty).collect();
        let raw = self.raw_results(sql, types.len()).await?;
        sink.begin(&schema).map_err(data_err)?;
        let mut report = CopyReport::default();
        let q = sqlx::raw_sql(AssertSqlSafe(sql.to_string()));
        let mut emit = |values: Vec<Value>, report: &mut CopyReport| {
            report.rows += 1;
            let row = Row {
                row: report.rows,
                values,
            };
            if let Some(reason) = sink.write(&row).map_err(data_err)? {
                report.rejected.push((report.rows, reason));
            }
            Ok::<_, DbError>(())
        };
        // `seen`: the storage class of each value, for SQLite columns whose
        // declared type the driver does not map (e.g. `DECIMAL(14,2)`).
        let typed = |texts: Vec<Option<Vec<u8>>>, seen: Option<Vec<DataType>>| {
            texts
                .into_iter()
                .enumerate()
                .map(|(i, t)| {
                    let ty = match (&seen, types[i]) {
                        (Some(seen), DataType::String) => seen[i],
                        (_, ty) => ty,
                    };
                    match (raw[i], t) {
                        (value::Raw::Binary, Some(b)) => value::hex_text(&b),
                        (value::Raw::Bit, Some(b)) => value::bit_value(&b),
                        (_, t) => value::from_text(ty, t),
                    }
                })
                .collect::<Vec<Value>>()
        };
        match &mut self.conn {
            Conn::Ora(c) => {
                c.for_each_row(sql, |texts| {
                    let texts = texts
                        .into_iter()
                        .map(|t| t.map(String::into_bytes))
                        .collect();
                    emit(typed(texts, None), &mut report)
                })?;
            }
            Conn::Ms(c) => {
                mssql::for_each_row(c, sql, |texts| {
                    let texts = texts
                        .into_iter()
                        .map(|t| t.map(String::into_bytes))
                        .collect();
                    emit(typed(texts, None), &mut report)
                })
                .await?;
            }
            Conn::Pg(c) => {
                let mut s = q.fetch(c);
                while let Some(r) = s.try_next().await? {
                    let texts = (0..r.len())
                        .map(|i| {
                            r.try_get_unchecked::<Option<String>, _>(i)
                                .map(|v| v.map(String::into_bytes))
                        })
                        .collect::<Result<Vec<_>, _>>()?;
                    emit(typed(texts, None), &mut report)?;
                }
            }
            Conn::My(c) => {
                let mut s = q.fetch(c);
                while let Some(r) = s.try_next().await? {
                    let texts = (0..r.len())
                        .map(|i| r.try_get_unchecked::<Option<Vec<u8>>, _>(i))
                        .collect::<Result<Vec<_>, _>>()?;
                    emit(typed(texts, None), &mut report)?;
                }
            }
            Conn::Lite(_)
                if self
                    .lite
                    .as_ref()
                    .and_then(lite::Reader::open)
                    .map(|r| r.for_each_row(sql, &types, |values| emit(values, &mut report)))
                    .transpose()?
                    == Some(true) => {}
            Conn::Lite(c) => {
                let mut s = q.fetch(c);
                while let Some(r) = s.try_next().await? {
                    let texts = (0..r.len())
                        .map(|i| {
                            r.try_get_unchecked::<Option<String>, _>(i)
                                .map(|v| v.map(String::into_bytes))
                        })
                        .collect::<Result<Vec<_>, _>>()?;
                    // A blob (bytes that are not text) reads as hex.
                    let blob: Vec<bool> = (0..r.len())
                        .map(|i| Ok(r.try_get_raw(i)?.type_info().name() == "BLOB"))
                        .collect::<Result<_, sqlx::Error>>()?;
                    let mut values: Vec<Option<Value>> = vec![None; r.len()];
                    for (i, &is_blob) in blob.iter().enumerate() {
                        if is_blob {
                            let bytes = r.try_get_unchecked::<Option<Vec<u8>>, _>(i)?;
                            values[i] = bytes.map(|b| value::hex_text(&b));
                        }
                    }
                    let seen = (0..r.len())
                        .map(|i| {
                            Ok(match r.try_get_raw(i)?.type_info().name() {
                                "INTEGER" => DataType::Integer,
                                // DECIMAL columns are stored as REAL.
                                "REAL" => DataType::Decimal {
                                    precision: 38,
                                    scale: 0,
                                },
                                _ => DataType::String,
                            })
                        })
                        .collect::<Result<Vec<_>, sqlx::Error>>()?;
                    let mut row = typed(texts, Some(seen));
                    for (at, hex) in row.iter_mut().zip(values) {
                        if let Some(hex) = hex {
                            *at = hex;
                        }
                    }
                    emit(row, &mut report)?;
                }
            }
        }
        sink.finish().map_err(data_err)?;
        Ok(report)
    }

    /// The columns of `table` for creating a copy of it elsewhere
    /// ([`create_table`]); empty if the table does not exist.
    pub async fn column_defs(&mut self, table: &str) -> Result<Vec<ColumnDef>, DbError> {
        let d = self.dialect;
        let (schema, name) = match table.rsplit_once('.') {
            Some((s, t)) => (Some(s), t),
            None => (None, table),
        };
        let types = self.column_types(table).await?;
        let sql = match d {
            Dialect::Oracle => format!(
                "SELECT column_name, {}, CASE WHEN nullable = 'Y' THEN 1 ELSE 0 END, \
                 CASE WHEN char_length > 0 THEN char_length END \
                 FROM all_tab_columns WHERE owner = {} AND table_name = {} ORDER BY column_id",
                oracle::DECLARED,
                schema.map_or(oracle::CURRENT_SCHEMA.to_string(), |s| {
                    d.quote_str(&oracle::stored_name(s))
                }),
                d.quote_str(&oracle::stored_name(name))
            ),
            Dialect::Sqlite => format!(
                "SELECT name, type, \"notnull\" = 0 FROM pragma_table_info({}{}) ORDER BY cid",
                d.quote_str(name),
                schema.map_or(String::new(), |s| format!(", {}", d.quote_str(s)))
            ),
            _ => {
                let current = match d {
                    Dialect::Postgres => "current_schema()",
                    Dialect::SqlServer => "SCHEMA_NAME()",
                    _ => "DATABASE()",
                };
                let full = match d {
                    Dialect::Postgres => "data_type",
                    // `decimal`, `nvarchar` ...; lengths and precision below.
                    Dialect::SqlServer => {
                        "data_type + CASE WHEN data_type IN ('decimal', 'numeric') \
                         THEN '(' + CAST(numeric_precision AS VARCHAR(5)) + ',' + CAST(numeric_scale AS VARCHAR(5)) + ')' ELSE '' END"
                    }
                    _ => "column_type",
                };
                let nullable = if d == Dialect::SqlServer {
                    "CASE WHEN is_nullable = 'YES' THEN 1 ELSE 0 END"
                } else {
                    "is_nullable = 'YES'"
                };
                format!(
                    "SELECT column_name, {full}, {nullable}, \
                     CASE WHEN character_maximum_length > 0 THEN character_maximum_length END \
                     FROM information_schema.columns \
                     WHERE table_schema = {} AND table_name = {}{} ORDER BY ordinal_position",
                    schema.map_or(current.to_string(), |s| d.quote_str(s)),
                    d.quote_str(name),
                    self.shown_only()
                )
            }
        };
        let rows = self.query_catalog(&sql).await?;
        Ok(rows
            .into_iter()
            .zip(types)
            .map(|(r, (_, ty))| {
                let get = |i: usize| r.get(i).cloned().flatten().unwrap_or_default();
                let declared = get(1);
                // SQLite: VARCHAR(20) is only in the declared type.
                let length = get(3).parse().ok().or_else(|| {
                    let l = declared.to_ascii_lowercase();
                    (l.starts_with("varchar") || l.starts_with("char"))
                        .then(|| l.split_once('(')?.1.split_once(')')?.0.trim().parse().ok())
                        .flatten()
                });
                ColumnDef {
                    name: get(0),
                    ty,
                    declared,
                    length,
                    nullable: matches!(get(2).as_str(), "1" | "t" | "true"),
                }
            })
            .collect())
    }

    /// Leaves CockroachDB's hidden columns out of a column listing.
    fn shown_only(&self) -> &'static str {
        if self.cockroach {
            " AND is_hidden = 'NO'"
        } else {
            ""
        }
    }

    /// The columns of `table` (optionally `schema.table`) with their types,
    /// in table order; empty if the table does not exist. Used to convert
    /// source text (`1,234`, `令和8年11月4日`) before loading.
    pub async fn column_types(
        &mut self,
        table: &str,
    ) -> Result<Vec<(String, ColumnType)>, DbError> {
        let d = self.dialect;
        let (schema, name) = match table.rsplit_once('.') {
            Some((s, t)) => (Some(s), t),
            None => (None, table),
        };
        let sql = match d {
            Dialect::Oracle => format!(
                "SELECT column_name, {}, NULL, NULL \
                 FROM all_tab_columns WHERE owner = {} AND table_name = {} ORDER BY column_id",
                oracle::DECLARED,
                schema.map_or(oracle::CURRENT_SCHEMA.to_string(), |s| {
                    d.quote_str(&oracle::stored_name(s))
                }),
                d.quote_str(&oracle::stored_name(name))
            ),
            Dialect::Sqlite => format!(
                "SELECT name, type, NULL, NULL FROM pragma_table_info({}{}) ORDER BY cid",
                d.quote_str(name),
                schema.map_or(String::new(), |s| format!(", {}", d.quote_str(s)))
            ),
            _ => {
                let current = match d {
                    Dialect::Postgres => "current_schema()",
                    Dialect::SqlServer => "SCHEMA_NAME()",
                    _ => "DATABASE()",
                };
                format!(
                    "SELECT column_name, data_type, numeric_precision, numeric_scale \
                     FROM information_schema.columns \
                     WHERE table_schema = {} AND table_name = {}{} ORDER BY ordinal_position",
                    schema.map_or(current.to_string(), |s| d.quote_str(s)),
                    d.quote_str(name),
                    self.shown_only()
                )
            }
        };
        let rows = self.query_catalog(&sql).await?;
        Ok(rows
            .into_iter()
            .filter_map(|r| {
                let mut r = r.into_iter();
                let name = r.next()??;
                let declared = r.next().flatten().unwrap_or_default();
                let precision = r.next().flatten();
                let scale = r.next().flatten();
                let lower = declared.to_ascii_lowercase();
                // information_schema gives `numeric` / `decimal` without its
                // precision; add it back.
                let declared = match (precision, scale) {
                    (Some(p), Some(s)) if lower == "numeric" || lower == "decimal" => {
                        format!("{declared}({p},{s})")
                    }
                    _ => declared,
                };
                Some((name, ColumnType::from_declared(&declared)))
            })
            .collect())
    }

    /// The primary key columns of `table` (optionally `schema.table`), in
    /// key order; empty if it has none or does not exist.
    pub async fn primary_key(&mut self, table: &str) -> Result<Vec<String>, DbError> {
        let d = self.dialect;
        let (schema, name) = match table.rsplit_once('.') {
            Some((s, t)) => (Some(s), t),
            None => (None, table),
        };
        let sql = match d {
            Dialect::Oracle => format!(
                "SELECT cc.column_name FROM all_constraints c \
                 JOIN all_cons_columns cc ON cc.owner = c.owner AND cc.constraint_name = c.constraint_name \
                 WHERE c.constraint_type = 'P' AND c.owner = {} AND c.table_name = {} ORDER BY cc.position",
                schema.map_or(oracle::CURRENT_SCHEMA.to_string(), |s| {
                    d.quote_str(&oracle::stored_name(s))
                }),
                d.quote_str(&oracle::stored_name(name))
            ),
            Dialect::Sqlite => format!(
                "SELECT name FROM pragma_table_info({}{}) WHERE pk > 0 ORDER BY pk",
                d.quote_str(name),
                schema.map_or(String::new(), |s| format!(", {}", d.quote_str(s)))
            ),
            _ => {
                let current = match d {
                    Dialect::Postgres => "current_schema()",
                    Dialect::SqlServer => "SCHEMA_NAME()",
                    _ => "DATABASE()",
                };
                format!(
                    "SELECT k.column_name FROM information_schema.table_constraints c \
                     JOIN information_schema.key_column_usage k \
                     ON k.constraint_name = c.constraint_name AND k.table_schema = c.table_schema \
                     AND k.table_name = c.table_name \
                     WHERE c.constraint_type = 'PRIMARY KEY' AND c.table_schema = {} AND c.table_name = {} \
                     ORDER BY k.ordinal_position",
                    schema.map_or(current.to_string(), |s| d.quote_str(s)),
                    d.quote_str(name)
                )
            }
        };
        let rows = self.query_catalog(&sql).await?;
        Ok(rows
            .into_iter()
            .filter_map(|r| r.into_iter().next().flatten())
            .collect())
    }

    /// Settings that lose or confuse CJK text, for `hoppin db check`.
    /// With `table`, also checks that table.
    pub async fn check(&mut self, table: Option<&str>) -> Result<Vec<Finding>, DbError> {
        check::run(self, table).await
    }

    async fn first_i64(&mut self, sql: &str) -> Result<i64, DbError> {
        let rows = query_texts(&mut self.conn, sql).await?;
        let text = rows
            .first()
            .and_then(|r| r.first())
            .ok_or_else(|| DbError(format!("query returned no rows: {sql}")))?
            .clone()
            .ok_or_else(|| DbError(format!("query returned NULL: {sql}")))?;
        let t = text.trim();
        t.parse::<i64>()
            .or_else(|_| {
                // `3.000` from a DECIMAL expression.
                match t.split_once('.') {
                    Some((i, f)) if f.bytes().all(|b| b == b'0') => i.parse::<i64>(),
                    _ => t.parse::<i64>(),
                }
            })
            .map_err(|_| DbError(format!("expected a number, got {text:?}")))
    }
}

fn data_err(e: DataError) -> DbError {
    DbError(e.to_string())
}

/// Counts from [`Db::copy_query`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CopyReport {
    pub rows: u64,
    /// Rows the sink did not accept: (row number, reason).
    pub rejected: Vec<(u64, String)>,
}

impl Session for Db {
    fn dialect(&self) -> Dialect {
        self.dialect
    }

    async fn execute(&mut self, sql: &str) -> Result<(), String> {
        self.numbers = None;
        self.raw = None;
        run(&mut self.conn, sql).await.map_err(|e| e.0)
    }

    async fn query_i64(&mut self, sql: &str) -> Result<i64, String> {
        self.first_i64(sql).await.map_err(|e| e.0)
    }

    fn bulk_batch_rows(&self, columns: usize) -> Option<usize> {
        match self.conn {
            Conn::Pg(_) if self.cockroach => Some(1_000),
            Conn::Pg(_) => Some((500_000 / columns.max(1)).clamp(1_000, 50_000)),
            Conn::Ms(_) => Some(mssql::ROWS_PER_INSERT),
            Conn::Ora(_) => Some(oracle::ROWS_PER_INSERT),
            Conn::My(_) | Conn::Lite(_) => None,
        }
    }

    async fn insert_rows(
        &mut self,
        table: &str,
        columns: &[String],
        rows: &[Vec<Value>],
    ) -> Result<(), String> {
        if rows.is_empty() {
            return Ok(());
        }
        let d = self.dialect;
        let cols = columns
            .iter()
            .map(|c| d.quote_ident(c))
            .collect::<Vec<_>>()
            .join(", ");
        let raw = self.raw_columns(table, columns).await.map_err(|e| e.0)?;
        let is_raw = raw.iter().any(|r| *r != value::Raw::Plain);
        match &mut self.conn {
            Conn::Ms(c) => mssql::insert_rows(c, table, &cols, columns.len(), rows)
                .await
                .map_err(|e| e.0),
            Conn::Ora(c) => c
                .insert_rows(table, &cols, columns.len(), rows)
                .map_err(|e| e.0),
            Conn::Pg(c) if self.cockroach => {
                // CockroachDB's COPY cuts long text and ignores the scale of
                // a DECIMAL column without a word; INSERT checks both.
                let rows: Vec<String> = rows
                    .iter()
                    .map(|row| {
                        let values: Vec<String> = row
                            .iter()
                            .map(|v| match v {
                                Value::Null => "NULL".into(),
                                v => d.quote_str(&v.to_string()),
                            })
                            .collect();
                        format!("({})", values.join(", "))
                    })
                    .collect();
                let sql = format!("INSERT INTO {table} ({cols}) VALUES {}", rows.join(", "));
                sqlx::raw_sql(AssertSqlSafe(sql))
                    .execute(c)
                    .await
                    .map(|_| ())
                    .map_err(|e| DbError::from(e).0)
            }
            Conn::Pg(c) => {
                // COPY in text format: the server converts each value with
                // the column type's own input function, as for an INSERT.
                let mut data = Vec::with_capacity(rows.len() * columns.len() * 12);
                for row in rows {
                    if is_raw {
                        let row: Vec<Value> = row
                            .iter()
                            .enumerate()
                            .map(|(i, v)| match (raw[i], v) {
                                (value::Raw::Binary, Value::Text(t))
                                    if t.starts_with("0x") && value::hex_bytes(t).is_some() =>
                                {
                                    Value::Text(format!("\\x{}", &t[2..]))
                                }
                                _ => v.clone(),
                            })
                            .collect();
                        value::copy_text_row(&row, &mut data);
                    } else {
                        value::copy_text_row(row, &mut data);
                    }
                }
                let sql = format!("COPY {table} ({cols}) FROM STDIN");
                let mut copy = c.copy_in_raw(&sql).await.map_err(|e| DbError::from(e).0)?;
                if let Err(e) = copy.send(data).await {
                    let _ = copy.abort(e.to_string()).await;
                    return Err(DbError::from(e).0);
                }
                copy.finish()
                    .await
                    .map(|_| ())
                    .map_err(|e| DbError::from(e).0)
            }
            Conn::My(c) => {
                let one = format!("({})", vec!["?"; columns.len()].join(", "));
                let sql = format!(
                    "INSERT INTO {table} ({cols}) VALUES {}",
                    vec![one.as_str(); rows.len()].join(", ")
                );
                let mut q = sqlx::query(AssertSqlSafe(sql));
                for row in rows {
                    for (i, v) in row.iter().enumerate() {
                        q = match (raw[i], v) {
                            (value::Raw::Binary, Value::Text(t))
                                if value::hex_bytes(t).is_some() =>
                            {
                                q.bind(value::hex_bytes(t))
                            }
                            (value::Raw::Bit, Value::Int(n)) => q.bind(*n),
                            (value::Raw::Bit, Value::Bool(b)) => q.bind(i64::from(*b)),
                            _ => q.bind(value::to_mysql_text(v)),
                        };
                    }
                }
                q.execute(c).await.map(|_| ()).map_err(|e| e.to_string())
            }
            Conn::Lite(c) => {
                // Text values; SQLite's column affinity turns numbers into
                // INTEGER / REAL and keeps dates as ISO text. A whole number
                // for a column with such an affinity is bound as itself: it
                // is stored the same, without a copy and a parse per value.
                if !matches!(&self.numbers, Some((t, c, _)) if t == table && c == columns) {
                    let found = lite::takes_numbers(c, table, columns).await;
                    self.numbers = Some((table.to_owned(), columns.to_vec(), found));
                }
                let numeric = self.numbers.as_ref().map_or(&[][..], |n| &n.2);
                let one = format!("({})", vec!["?"; columns.len()].join(", "));
                let sql = format!(
                    "INSERT INTO {table} ({cols}) VALUES {}",
                    vec![one.as_str(); rows.len()].join(", ")
                );
                let mut q = sqlx::query(AssertSqlSafe(sql));
                for row in rows {
                    for (i, v) in row.iter().enumerate() {
                        q = match v {
                            Value::Text(t)
                                if raw[i] == value::Raw::Binary
                                    && value::hex_bytes(t).is_some() =>
                            {
                                q.bind(value::hex_bytes(t))
                            }
                            // Past 2^53 a REAL column would read the number
                            // and its text differently.
                            Value::Int(n)
                                if numeric.get(i) == Some(&true) && n.unsigned_abs() <= 1 << 53 =>
                            {
                                q.bind(*n)
                            }
                            v => q.bind(value::to_mysql_text(v)),
                        };
                    }
                }
                q.execute(c).await.map(|_| ()).map_err(|e| e.to_string())
            }
        }
    }
}

/// MySQL and MariaDB column types that hold geometry.
fn is_geometry(declared: &str) -> bool {
    let base = declared.split([' ', '(']).next().unwrap_or("");
    [
        "geometry",
        "point",
        "linestring",
        "polygon",
        "multipoint",
        "multilinestring",
        "multipolygon",
        "geometrycollection",
        "geomcollection",
    ]
    .iter()
    .any(|t| base.eq_ignore_ascii_case(t))
}

#[cfg(test)]
mod tests {
    #[tokio::test]
    async fn a_server_that_never_answers_is_given_up() {
        let never = std::future::pending::<Result<(), super::DbError>>();
        let e = super::answered_within(std::time::Duration::from_millis(20), never)
            .await
            .unwrap_err();
        assert!(e.to_string().contains("did not answer"), "{e}");
    }

    use super::*;

    #[test]
    fn deadlock_victims_are_recognised() {
        let e = DbError(
            "Transaction (Process ID 69) was deadlocked on lock resources with another process \
             and has been chosen as the deadlock victim. Rerun the transaction."
                .into(),
        );
        assert!(is_deadlock_victim(&e));
        assert!(!is_deadlock_victim(&DbError(
            "Invalid object name 'x'.".into()
        )));
    }

    #[test]
    fn urls() {
        assert_eq!(dialect_of_url("postgresql://h/db"), Some(Dialect::Postgres));
        assert_eq!(dialect_of_url("MARIADB://h/db"), Some(Dialect::MariaDb));
        assert_eq!(dialect_of_url("sqlserver://h"), Some(Dialect::SqlServer));
        assert_eq!(dialect_of_url("oracle://h"), Some(Dialect::Oracle));
        assert_eq!(dialect_of_url("db2://h"), None);
        assert_eq!(
            dialect_of_url("cockroachdb://h/db"),
            Some(Dialect::Postgres)
        );
        assert_eq!(dialect_of_url("yugabytedb://h/db"), Some(Dialect::Postgres));
        assert_eq!(dialect_of_url("tidb://h/db"), Some(Dialect::MySql));
        assert_eq!(dialect_of_url("sqlite::memory:"), Some(Dialect::Sqlite));
        assert_eq!(dialect_of_url("sqlite://売上.db"), Some(Dialect::Sqlite));
        assert_eq!(
            redact_url("mysql://root:p@ss:w@rd@db:3306/売上"),
            "mysql://root:***@db:3306/売上"
        );
        assert_eq!(redact_url("postgres://h/db"), "postgres://h/db");
    }

    #[derive(Default)]
    struct Collect(Vec<String>);

    impl RecordSink for Collect {
        fn begin(&mut self, schema: &Schema) -> Result<(), DataError> {
            self.0.push(format!("{:?}", schema.fields));
            Ok(())
        }
        fn write(&mut self, row: &Row) -> Result<Option<String>, DataError> {
            self.0.push(format!("{} {:?}", row.row, row.values));
            Ok(None)
        }
        fn finish(&mut self) -> Result<(), DataError> {
            Ok(())
        }
    }

    /// Reading a SQLite file directly gives what the driver gives.
    #[tokio::test(flavor = "current_thread")]
    async fn sqlite_file_read_matches_driver() {
        let file = std::env::temp_dir().join(format!(
            "hoppin-lite-{}-{:?}.db",
            std::process::id(),
            std::time::SystemTime::now()
        ));
        let url = format!("sqlite://{}?mode=rwc", file.display());
        let mut db = Db::connect(&url).await.unwrap();
        db.execute(
            "CREATE TABLE \"売上\" (id INTEGER PRIMARY KEY, n BIGINT, r REAL, \
             d DECIMAL(14,2), dt DATE, ts DATETIME, b BOOLEAN, s TEXT, x)",
        )
        .await
        .unwrap();
        let reals = [
            "0.1",
            "0.3",
            "49.47",
            "1e15",
            "1e16",
            "1e17",
            "123456789012345678",
            "5e-324",
            "1.7976931348623157e308",
            "-0.0",
            "1.0/3",
            "2.0/3*1e-7",
            "7639.725",
            "-1e300",
        ];
        for (i, r) in reals.iter().enumerate() {
            db.execute(&format!(
                "INSERT INTO \"売上\" VALUES ({i}, {}, {r}, {r}, '2026-01-31', \
                 '2026-01-31 12:34:56', {}, '漢字 {i}', {})",
                i64::MAX - i as i64,
                i % 2,
                ["NULL", "1", "2.5", "'t'", "x'41'"][i % 5]
            ))
            .await
            .unwrap();
        }
        let queries = [
            "SELECT * FROM \"売上\"",
            "SELECT r * 3, n - 1, d || '!', typeof(x) FROM \"売上\" ORDER BY r DESC",
            "SELECT 1; SELECT 2",
        ];
        for sql in queries {
            let mut direct = Collect::default();
            let mut driver = Collect::default();
            assert!(db.lite.is_some());
            db.copy_query(sql, &mut direct).await.unwrap();
            let lite = db.lite.take();
            db.copy_query(sql, &mut driver).await.unwrap();
            db.lite = lite;
            assert_eq!(direct.0, driver.0, "{sql}");
        }
        // Bytes that are not UTF-8 come as hex (the driver stops there).
        let mut direct = Collect::default();
        db.copy_query("SELECT x'FF00'", &mut direct).await.unwrap();
        assert!(direct.0[1].contains("0xFF00"), "{:?}", direct.0);
        drop(db);
        let _ = std::fs::remove_file(&file);
    }
}
