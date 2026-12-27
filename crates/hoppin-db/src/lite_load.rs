//! Loading into a SQLite file without the async driver.
//!
//! A load is a few statements and many large `INSERT`s. Run through sqlx,
//! each value is copied into an argument list and every binding is freed after
//! every batch, which costs about as much as SQLite's own work. [`Loader`]
//! runs the same statements with the same settings on its own connection and
//! thread. Every statement of the load goes through it, so the temporary
//! stage table and the transaction stay on one connection.

use std::fmt::Write as _;
use std::path::Path;
use std::sync::mpsc;
use std::thread::JoinHandle;
use std::time::Duration;

use hoppin_core::data::Value;
use hoppin_core::sql::{Dialect, Session};
use rusqlite::types::{ToSqlOutput, ValueRef};
use rusqlite::{Connection, OpenFlags, Statement};
use tokio::sync::oneshot;

use crate::{Db, lite, value};

/// The [`Session`] to run a plan on, from [`Db::loader`].
pub struct Loader<'a> {
    db: &'a mut Db,
    worker: Option<Worker>,
    /// The last batch sent, kept for its buffers.
    spare: Batch,
}

impl Db {
    /// A session for loading rows. For a SQLite file it writes on a
    /// connection of its own; for anything else it is this connection. Use
    /// one `Loader` for every statement of a load, and no transaction must be
    /// open on this connection while it lives.
    pub fn loader(&mut self) -> Loader<'_> {
        let worker = self
            .lite
            .as_deref()
            .filter(|_| self.lite_writable)
            .and_then(Worker::start);
        Loader {
            db: self,
            worker,
            spare: Batch::default(),
        }
    }
}

impl Session for Loader<'_> {
    fn dialect(&self) -> Dialect {
        self.db.dialect()
    }

    async fn execute(&mut self, sql: &str) -> Result<(), String> {
        let Some(worker) = &self.worker else {
            return Session::execute(&mut *self.db, sql).await;
        };
        // The driver's own connection may have cached what it knew.
        self.db.forget_schema();
        let (reply, answer) = oneshot::channel();
        worker.send(Job::Execute(sql.to_owned(), reply))?;
        answer.await.map_err(|_| gone())?
    }

    async fn query_i64(&mut self, sql: &str) -> Result<i64, String> {
        let Some(worker) = &self.worker else {
            return Session::query_i64(&mut *self.db, sql).await;
        };
        let (reply, answer) = oneshot::channel();
        worker.send(Job::Query(sql.to_owned(), reply))?;
        answer.await.map_err(|_| gone())?
    }

    fn bulk_batch_rows(&self, columns: usize) -> Option<usize> {
        self.db.bulk_batch_rows(columns)
    }

    async fn insert_rows(
        &mut self,
        table: &str,
        columns: &[String],
        rows: &[Vec<Value>],
    ) -> Result<(), String> {
        let Some(worker) = &self.worker else {
            return Session::insert_rows(&mut *self.db, table, columns, rows).await;
        };
        if rows.is_empty() {
            return Ok(());
        }
        // Everything is sent before the first await: the caller reads the
        // next rows while this batch is written.
        let mut batch = std::mem::take(&mut self.spare);
        batch.fill(rows);
        let (reply, answer) = oneshot::channel();
        worker.send(Job::Insert {
            table: table.to_owned(),
            columns: columns.to_vec(),
            batch,
            reply,
        })?;
        let (batch, result) = answer.await.map_err(|_| gone())?;
        self.spare = batch;
        result
    }
}

fn gone() -> String {
    "the SQLite writer stopped".into()
}

enum Job {
    Execute(String, oneshot::Sender<Result<(), String>>),
    Query(String, oneshot::Sender<Result<i64, String>>),
    Insert {
        table: String,
        columns: Vec<String>,
        batch: Batch,
        reply: oneshot::Sender<(Batch, Result<(), String>)>,
    },
}

struct Worker {
    jobs: Option<mpsc::Sender<Job>>,
    thread: Option<JoinHandle<()>>,
}

impl Worker {
    /// `None` when the file can't be opened this way; the load then goes
    /// through sqlx.
    fn start(path: &Path) -> Option<Worker> {
        let conn = open(path).ok()?;
        let (jobs, inbox) = mpsc::channel();
        let thread = std::thread::Builder::new()
            .name("hoppin-sqlite-writer".into())
            .spawn(move || work(&conn, &inbox))
            .ok()?;
        Some(Worker {
            jobs: Some(jobs),
            thread: Some(thread),
        })
    }

    fn send(&self, job: Job) -> Result<(), String> {
        self.jobs
            .as_ref()
            .and_then(|jobs| jobs.send(job).ok())
            .ok_or_else(gone)
    }
}

impl Drop for Worker {
    /// Closes the connection, which rolls back a transaction left open,
    /// before the caller goes on.
    fn drop(&mut self) {
        self.jobs = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// A connection set up as sqlx sets up its own.
fn open(path: &Path) -> rusqlite::Result<Connection> {
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let conn = Connection::open_with_flags(path, flags)?;
    conn.busy_timeout(Duration::from_secs(5))?;
    conn.execute_batch("PRAGMA foreign_keys = ON")?;
    Ok(conn)
}

/// The error text sqlx gives for the same failure.
fn message(e: rusqlite::Error) -> String {
    let (code, text) = match e {
        rusqlite::Error::SqliteFailure(code, Some(text)) => (code.extended_code, text),
        rusqlite::Error::SqlInputError { error, msg, .. } => (error.extended_code, msg),
        e => return e.to_string(),
    };
    format!("error returned from database: (code: {code}) {text}")
}

/// What the columns of the last table loaded take.
struct Columns {
    table: String,
    columns: Vec<String>,
    /// [`lite::takes_numbers`].
    numeric: Vec<bool>,
    binary: Vec<bool>,
}

fn work(conn: &Connection, inbox: &mpsc::Receiver<Job>) {
    let mut known: Option<Columns> = None;
    // The `INSERT` for the last table, columns and number of rows.
    let mut insert: Option<(String, Statement<'_>)> = None;
    for job in inbox {
        match job {
            Job::Execute(sql, reply) => {
                known = None;
                insert = None;
                let _ = reply.send(conn.execute_batch(&sql).map_err(message));
            }
            Job::Query(sql, reply) => {
                let _ = reply.send(first_i64(conn, &sql));
            }
            Job::Insert {
                table,
                columns,
                batch,
                reply,
            } => {
                if !matches!(&known, Some(k) if k.table == table && k.columns == columns) {
                    known = Some(describe(conn, table.clone(), columns.clone()));
                }
                let result = known.as_ref().map_or(Ok(()), |known| {
                    write_batch(conn, &mut insert, known, &batch)
                });
                let _ = reply.send((batch, result));
            }
        }
    }
}

/// All columns plain and as text when the table's cannot be read.
fn describe(conn: &Connection, table: String, columns: Vec<String>) -> Columns {
    let declared = declared_types(conn, &table).unwrap_or_default();
    let find = |column: &String| {
        declared
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case(column))
            .map(|(_, ty)| ty.as_str())
    };
    let numeric = columns
        .iter()
        .map(|c| find(c).is_some_and(lite::has_affinity))
        .collect();
    let binary = columns
        .iter()
        .map(|c| find(c).is_some_and(|t| value::Raw::of_declared(t) == value::Raw::Binary))
        .collect();
    Columns {
        table,
        columns,
        numeric,
        binary,
    }
}

fn declared_types(conn: &Connection, table: &str) -> rusqlite::Result<Vec<(String, String)>> {
    let mut stmt = conn.prepare(&format!("PRAGMA table_info({table})"))?;
    let rows = stmt.query_map([], |r| Ok((r.get(1)?, r.get(2)?)))?;
    rows.collect()
}

fn write_batch<'c>(
    conn: &'c Connection,
    insert: &mut Option<(String, Statement<'c>)>,
    known: &Columns,
    batch: &Batch,
) -> Result<(), String> {
    let width = known.columns.len();
    let cols = known
        .columns
        .iter()
        .map(|c| Dialect::Sqlite.quote_ident(c))
        .collect::<Vec<_>>()
        .join(", ");
    let one = format!("({})", vec!["?"; width].join(", "));
    let sql = format!(
        "INSERT INTO {} ({cols}) VALUES {}",
        known.table,
        vec![one.as_str(); batch.rows].join(", ")
    );
    if !matches!(insert, Some((s, _)) if *s == sql) {
        let stmt = conn.prepare(&sql).map_err(message)?;
        *insert = Some((sql, stmt));
    }
    let Some((_, stmt)) = insert else {
        return Ok(());
    };
    let mut digits = String::new();
    for (i, cell) in batch.cells.iter().enumerate() {
        let column = i % width;
        let bytes;
        let value = match *cell {
            Cell::Null => ValueRef::Null,
            // Past 2^53 a REAL column would read the number and its text
            // differently.
            Cell::Int(n) if known.numeric[column] && n.unsigned_abs() <= 1 << 53 => {
                ValueRef::Integer(n)
            }
            Cell::Int(n) => {
                digits.clear();
                let _ = write!(digits, "{n}");
                ValueRef::Text(digits.as_bytes())
            }
            Cell::Text(start, end) => {
                let text = &batch.text[start..end];
                match value::hex_bytes(text).filter(|_| known.binary[column]) {
                    Some(b) => {
                        bytes = b;
                        ValueRef::Blob(&bytes)
                    }
                    None => ValueRef::Text(text.as_bytes()),
                }
            }
            Cell::Other(start, end) => ValueRef::Text(&batch.text.as_bytes()[start..end]),
        };
        stmt.raw_bind_parameter(i + 1, ToSqlOutput::Borrowed(value))
            .map_err(message)?;
    }
    stmt.raw_execute().map(|_| ()).map_err(message)
}

/// As [`Session::query_i64`] on [`Db`].
fn first_i64(conn: &Connection, sql: &str) -> Result<i64, String> {
    let mut stmt = conn.prepare(sql).map_err(message)?;
    let mut rows = stmt.raw_query();
    let row = rows
        .next()
        .map_err(message)?
        .ok_or_else(|| format!("query returned no rows: {sql}"))?;
    let text = match row.get_ref(0).map_err(message)? {
        ValueRef::Null => return Err(format!("query returned NULL: {sql}")),
        ValueRef::Integer(n) => return Ok(n),
        ValueRef::Real(f) => conn
            .query_row("SELECT CAST(?1 AS TEXT)", [f], |r| r.get::<_, String>(0))
            .map_err(message)?,
        ValueRef::Text(b) | ValueRef::Blob(b) => String::from_utf8_lossy(b).into_owned(),
    };
    crate::whole_number(&text)
}

/// The values of a batch of rows, with all their text in one buffer.
#[derive(Default)]
struct Batch {
    cells: Vec<Cell>,
    text: String,
    rows: usize,
}

#[derive(Clone, Copy)]
enum Cell {
    Null,
    Int(i64),
    /// Text that a binary column reads as hex.
    Text(usize, usize),
    Other(usize, usize),
}

impl Batch {
    fn fill(&mut self, rows: &[Vec<Value>]) {
        self.cells.clear();
        self.text.clear();
        self.rows = rows.len();
        for v in rows.iter().flatten() {
            let start = self.text.len();
            let cell = match v {
                Value::Null => Cell::Null,
                Value::Int(n) => Cell::Int(*n),
                Value::Text(t) => {
                    self.text.push_str(t);
                    Cell::Text(start, self.text.len())
                }
                Value::Decimal(t) => {
                    self.text.push_str(t);
                    Cell::Other(start, self.text.len())
                }
                Value::Bool(b) => {
                    self.text.push(if *b { '1' } else { '0' });
                    Cell::Other(start, self.text.len())
                }
                other => {
                    let _ = write!(self.text, "{other}");
                    Cell::Other(start, self.text.len())
                }
            };
            self.cells.push(cell);
        }
    }
}
