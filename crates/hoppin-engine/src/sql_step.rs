//! `sql` steps: the rows of the step before as a table, changed with a
//! SELECT.
//!
//! ```toml
//! [[steps]]
//! name = "支店別"
//! type = "sql"
//! sql = "SELECT 支店, SUM(金額) AS 合計 FROM 売上 GROUP BY 支店"
//! ```
//!
//! The rows go into a private SQLite database (in memory up to a budget,
//! then in a temporary file), and the query runs when the last one is in.
//! See [`compile`] for what happens to the query on the way, and
//! [`native`] for the simple queries that do not need the database.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};

use hoppin_core::data::{DataError, DataType, Field, Location, Row, Schema, Value};
use rusqlite::{Connection, params_from_iter};
use sqlparser::ast::{Query, Statement};
use sqlparser::dialect::SQLiteDialect;
use sqlparser::keywords::Keyword;
use sqlparser::parser::Parser;
use sqlparser::tokenizer::{Token, Tokenizer};

use crate::spill::DEFAULT_MEMORY;
use crate::transform::{Outcome, Rows, Transform};
use crate::user_functions::Functions;

mod compile;
mod native;
mod values;

pub(crate) use compile::is_sql_function;
use compile::{Table, compile};
use values::Places;

/// The name of the rows of the step before, besides that step's own.
pub const INPUT: &str = "input";
const MAX_CHARS: usize = 100_000;
/// Rows loaded or handed on at a time.
const BATCH: usize = 1024;

/// Settings of a `sql` step.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SqlOptions {
    pub sql: String,
    /// The step whose rows are a second table.
    pub with: Option<String>,
    pub memory: Option<String>,
    /// The pipeline's functions, filled in before a run.
    pub functions: Vec<(String, String)>,
}

/// Longest run of words without a comma or bracket: `a + a + a ...` nests as
/// deep as it is long.
const MAX_RUN: usize = 2_000;
const MAX_SETS: usize = 50;

/// Runs `f` with room for deeply nested queries, whatever thread this is.
fn with_stack<T: Send>(f: impl FnOnce() -> Result<T, String> + Send) -> Result<T, String> {
    std::thread::scope(|s| {
        std::thread::Builder::new()
            .stack_size(64 << 20)
            .spawn_scoped(s, f)
            .map_err(|e| e.to_string())?
            .join()
            .unwrap_or_else(|_| Err("the query could not be read".into()))
    })
}

/// Refuses what would make a tree too deep to walk.
fn check_length(sql: &str) -> Result<(), String> {
    if sql.len() > MAX_CHARS {
        return Err("the query is longer than 100,000 characters".into());
    }
    let tokens = Tokenizer::new(&SQLiteDialect {}, sql)
        .tokenize()
        .map_err(|e| e.to_string())?;
    let mut open = vec![0];
    let mut sets = 0;
    for t in tokens {
        match t {
            Token::Whitespace(_) => {}
            Token::LParen => open.push(0),
            Token::RParen if open.len() > 1 => {
                open.pop();
            }
            Token::Comma => *open.last_mut().expect("never empty") = 0,
            Token::Word(w) if matches!(w.keyword, Keyword::WHEN | Keyword::THEN) => {
                *open.last_mut().expect("never empty") = 0;
            }
            t => {
                if let Token::Word(w) = &t
                    && matches!(
                        w.keyword,
                        Keyword::UNION | Keyword::EXCEPT | Keyword::INTERSECT
                    )
                {
                    sets += 1;
                }
                let run = open.last_mut().expect("never empty");
                *run += 1;
                if *run > MAX_RUN || sets > MAX_SETS {
                    return Err(
                        "the query is too long to be read safely; use IN (...) for a long list of \
                         values, or a second step"
                            .into(),
                    );
                }
            }
        }
    }
    Ok(())
}

/// To be called inside [`with_stack`], where the result is also dropped.
fn parse(sql: &str) -> Result<Box<Query>, String> {
    check_length(sql)?;
    let mut all = Parser::parse_sql(&SQLiteDialect {}, sql).map_err(|e| {
        let e = e.to_string();
        e.strip_prefix("sql parser error: ")
            .unwrap_or(&e)
            .to_string()
    })?;
    match (all.pop(), all.is_empty()) {
        (Some(Statement::Query(q)), true) => Ok(q),
        (None, _) => Err("the query is empty".into()),
        (Some(_), false) => Err("write one SELECT, not several statements".into()),
        _ => Err(
            "only a SELECT can be written here (to change a database, use a db-output step or a \
             workflow's sql action)"
                .into(),
        ),
    }
}

/// Checks that `sql` is one SELECT.
pub(crate) fn check_syntax(sql: &str) -> Result<(), String> {
    with_stack(|| parse(sql).map(|_| ()))
}

/// One of the two tables.
#[derive(Default)]
struct Side {
    schema: Schema,
    /// Columns the query reads, the only ones loaded.
    used: Vec<usize>,
    /// Those among them that are text read as numbers.
    numbers: Vec<usize>,
    insert: String,
    waiting: Vec<Row>,
}

/// See the module.
pub struct SqlStep {
    query: String,
    functions: Functions,
    memory: usize,
    main: Vec<String>,
    second: Option<String>,
    sides: [Side; 2],
    select: String,
    types: Vec<DataType>,
    places: Places,
    /// Fills the tables while the next rows are read.
    loader: Option<Loader>,
    /// For a query that takes the first rows of the input as they are: how
    /// many it can read, and how many were loaded.
    wanted: Option<u64>,
    loaded: u64,
    /// For a simple query, which then does not use `fallback` unless its
    /// plan leaves the result to SQLite.
    native: Option<native::Native>,
    fallback: Option<Connection>,
    /// How the query is run, for [`Transform::explain`].
    how: String,
    /// Off to have SQLite run every query.
    simple: bool,
    stop: Arc<AtomicBool>,
    cancel: Option<Arc<AtomicBool>>,
}

fn err(e: impl std::fmt::Display) -> DataError {
    DataError::new(Location::default(), e.to_string())
}

/// What SQLite reports, without its own wrapping.
fn message(e: rusqlite::Error) -> String {
    match e {
        rusqlite::Error::SqliteFailure(e, text) => match e.code {
            rusqlite::ErrorCode::OperationInterrupted => crate::runner::CANCELLED.into(),
            rusqlite::ErrorCode::DiskFull => {
                "no space left for the temporary file of the sql step (set `memory` higher or free \
                 disk space)"
                    .into()
            }
            _ => text.unwrap_or_else(|| e.to_string()),
        },
        e => e.to_string(),
    }
}

impl SqlStep {
    pub fn new(
        sql: &str,
        functions: &[(String, String)],
        memory: Option<usize>,
    ) -> Result<SqlStep, String> {
        check_syntax(sql).map_err(|e| format!("sql: {e}"))?;
        Ok(SqlStep {
            query: sql.to_string(),
            functions: Functions::new(functions)?,
            memory: memory.unwrap_or(DEFAULT_MEMORY),
            main: Vec::new(),
            second: None,
            sides: Default::default(),
            select: String::new(),
            types: Vec::new(),
            places: Places::default(),
            loader: None,
            wanted: None,
            loaded: 0,
            native: None,
            fallback: None,
            how: String::new(),
            simple: true,
            stop: Arc::default(),
            cancel: None,
        })
    }

    /// Has SQLite run the query even when it is simple enough to do without,
    /// to compare the two.
    pub fn sqlite_only(mut self) -> SqlStep {
        self.simple = false;
        self
    }

    /// Prepares the database and the query; gives the columns of the result.
    fn open(&mut self) -> Result<Schema, String> {
        let mut names = vec![INPUT.to_string()];
        // Several steps feeding the main input have no one name.
        if let [one] = &self.main[..]
            && one != INPUT
        {
            names.push(one.clone());
        }
        let mut tables = vec![Table {
            names,
            schema: &self.sides[0].schema,
        }];
        if let Some(name) = &self.second {
            tables.push(Table {
                names: vec![name.clone()],
                schema: &self.sides[1].schema,
            });
        }
        let c = with_stack(|| compile(&*parse(&self.query)?, &tables, &self.functions))?;
        // A nameless database: SQLite deletes its file when it is closed.
        let conn = Connection::open("").map_err(message)?;
        let kib = (self.memory / 1024).clamp(1024, i32::MAX as usize);
        conn.execute_batch(&format!(
            "PRAGMA journal_mode = OFF; PRAGMA synchronous = OFF; PRAGMA cache_size = -{kib}; \
             PRAGMA case_sensitive_like = ON; BEGIN"
        ))
        .map_err(message)?;
        let tables_read = 1 + usize::from(self.second.is_some());
        let calcs = c.calcs.clone();
        let conversions = c.conversions.clone();
        values::register(&conn, c.calcs, c.conversions, &self.places).map_err(message)?;
        for (i, used) in c.used.into_iter().enumerate() {
            let side = &mut self.sides[i];
            side.used = used.into_iter().collect();
            side.numbers = c.numbers.iter().filter(|n| n.0 == i).map(|n| n.1).collect();
            // `n` keeps the number of rows when no column is read.
            let columns: Vec<String> = side.used.iter().map(|c| format!("c{c}")).collect();
            let columns = if columns.is_empty() {
                vec!["n".to_string()]
            } else {
                columns
            };
            conn.execute_batch(&format!("CREATE TABLE t{i} ({})", columns.join(", ")))
                .map_err(message)?;
            side.insert = format!(
                "INSERT INTO t{i} VALUES ({})",
                vec!["?"; columns.len()].join(", ")
            );
        }
        let mut sql = c.sql;
        conn.prepare(&sql).map_err(message)?;
        self.wanted = self.second.is_none().then(|| first_rows(&sql)).flatten();
        self.types = c.columns.iter().map(|c| c.1).collect();
        let names = c.columns.clone();
        // A query calculating changing values is left to SQLite: should the
        // result not fit in memory, it starts again from the rows.
        let mut plan = (!c.volatile)
            .then(|| {
                let used: Vec<Vec<(String, DataType)>> = self.sides[..tables_read]
                    .iter()
                    .map(|side| {
                        side.used
                            .iter()
                            .map(|&i| (format!("c{i}"), side.schema.fields[i].ty))
                            .collect()
                    })
                    .collect();
                with_stack(|| Ok(native::Plan::read(&sql, &calcs, &conversions, &used, names)))
            })
            .transpose()?
            .flatten();
        // SQLite would choose which table of a join to read in the outer
        // loop, and in which order to give the matches. Both are fixed, with
        // or without it, so that the rows come in one order.
        if let Some(join) = plan.as_ref().and_then(|p| p.join.as_ref()) {
            conn.execute_batch(&format!(
                "CREATE INDEX j ON t{} ({})",
                join.inner,
                join.index.join(", ")
            ))
            .map_err(message)?;
            let inner = format!("JOIN t{} AS r1 ON", join.inner);
            let forced = format!("JOIN t{} AS r1 INDEXED BY j ON", join.inner);
            sql = sql.replacen(&inner, &forced, 1).replacen(
                &format!(" AS r0 {forced}"),
                &format!(" AS r0 CROSS {forced}"),
                1,
            );
            conn.prepare(&sql).map_err(message)?;
        }
        if !self.simple {
            plan = None;
        }
        self.how = match &plan {
            Some(_) => "without SQLite (SQLite takes over if the result does not fit in \
                        memory, or to report an error)"
                .into(),
            None => {
                let why = if c.volatile {
                    "values that change from one row to the next (random, now, uuid)"
                } else {
                    native::why_not(&sql)
                };
                format!("in SQLite: {why}")
            }
        };
        self.select = sql;
        match plan {
            Some(plan) => {
                self.native = Some(native::Native::new(plan, self.places.clone(), self.memory));
                self.fallback = Some(conn);
            }
            None => {
                let inserts = [0, 1].map(|i| self.sides[i].insert.clone());
                self.loader = Some(Loader::start(conn, inserts));
            }
        }
        Ok(Schema::new(
            c.columns
                .into_iter()
                .map(|(name, ty)| Field::new(name, ty))
                .collect(),
        ))
    }

    fn add(&mut self, side: usize, row: Row) -> Result<(), DataError> {
        self.sides[side].waiting.push(row);
        if self.sides[side].waiting.len() >= BATCH {
            self.load(side)?;
        }
        Ok(())
    }

    /// Converts the waiting rows and hands them to the loading thread.
    fn load(&mut self, side: usize) -> Result<(), DataError> {
        let s = &mut self.sides[side];
        if s.waiting.is_empty() {
            return Ok(());
        }
        let mut batch = Vec::with_capacity(s.waiting.len());
        let native = &mut self.native;
        let mut waiting = std::mem::take(&mut s.waiting);
        for mut row in waiting.drain(..) {
            let mut values = Vec::with_capacity(s.used.len().max(1));
            let mut kept = Vec::with_capacity(if native.is_some() { s.used.len() } else { 0 });
            for &i in &s.used {
                let v = std::mem::replace(&mut row.values[i], Value::Null);
                match &v {
                    Value::Text(t) if s.numbers.contains(&i) => {
                        if let Some(n) = hoppin_core::number::parse_number(t.trim()) {
                            self.places.see(&Value::Decimal(n));
                        }
                    }
                    v => self.places.see(v),
                }
                let f = &s.schema.fields[i];
                let at = |e| {
                    DataError::new(
                        Location::default()
                            .with_row(row.row)
                            .with_column(f.name.clone()),
                        e,
                    )
                };
                if native.is_some() {
                    let v = crate::expr::conform_into(v, f.ty);
                    values::check(&v, f.ty).map_err(at)?;
                    kept.push(v);
                } else {
                    values.push(values::to_sql(v, f.ty).map_err(at)?);
                }
            }
            if let Some(native) = native {
                native.add(
                    side,
                    Row {
                        row: row.row,
                        values: std::mem::take(&mut kept),
                    },
                )?;
                continue;
            }
            if values.is_empty() {
                values.push(rusqlite::types::Value::Null);
            }
            // Rows past the last one the query can reach are only checked.
            if self.wanted.is_none_or(|w| self.loaded < w) {
                self.loaded += 1;
                batch.push(values);
            }
        }
        s.waiting = waiting;
        if let Some(native) = native {
            if native.gives_up()? {
                let native = self.native.take().expect("just used");
                self.replay(native)?;
            }
            return Ok(());
        }
        let loader = self.loader.as_ref().ok_or_else(|| err("not prepared"))?;
        if !batch.is_empty() && loader.send.send((side, batch)).is_err() {
            // The thread stopped: say why.
            self.loaded_database()?;
        }
        Ok(())
    }

    /// Gives SQLite the rows kept for a result the plan leaves to it.
    fn replay(&mut self, native: native::Native) -> Result<(), DataError> {
        let conn = self.fallback.take().ok_or_else(|| err("not prepared"))?;
        let inserts = [0, 1].map(|i| self.sides[i].insert.clone());
        let loader = Loader::start(conn, inserts);
        for (i, kept) in native.kept.iter().enumerate() {
            let side = &self.sides[i];
            let types: Vec<DataType> = side
                .used
                .iter()
                .map(|&c| side.schema.fields[c].ty)
                .collect();
            let mut batch = Vec::with_capacity(BATCH);
            for row in kept.iter() {
                let mut values = row?
                    .values
                    .iter()
                    .zip(&types)
                    .map(|(v, ty)| values::to_sql(v.clone(), *ty))
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(err)?;
                if values.is_empty() {
                    values.push(rusqlite::types::Value::Null);
                }
                batch.push(values);
                // A thread that stopped says why when it is joined.
                if batch.len() == BATCH
                    && loader.send.send((i, std::mem::take(&mut batch))).is_err()
                {
                    break;
                }
            }
            if !batch.is_empty() {
                let _ = loader.send.send((i, batch));
            }
        }
        self.loader = Some(loader);
        Ok(())
    }

    /// Waits for the loading thread and takes the database back.
    fn loaded_database(&mut self) -> Result<Connection, DataError> {
        let Loader { send, thread } = self.loader.take().ok_or_else(|| err("not prepared"))?;
        drop(send);
        thread
            .join()
            .map_err(|_| err("the rows could not be loaded"))?
            .map_err(err)
    }
}

/// Rows of one table, as SQLite keeps them.
type Loaded = (usize, Vec<Vec<rusqlite::types::Value>>);

struct Loader {
    send: SyncSender<Loaded>,
    thread: std::thread::JoinHandle<Result<Connection, String>>,
}

impl Loader {
    fn start(conn: Connection, inserts: [String; 2]) -> Loader {
        let (send, batches) = sync_channel::<Loaded>(4);
        let thread = std::thread::spawn(move || {
            for (side, rows) in batches {
                let mut insert = conn.prepare(&inserts[side]).map_err(message)?;
                for values in rows {
                    insert.execute(params_from_iter(values)).map_err(message)?;
                }
            }
            Ok(conn)
        });
        Loader { send, thread }
    }
}

/// How many rows of the input the compiled query can use: only for a plain
/// `SELECT ... FROM` one table with `LIMIT`, which SQLite reads in order.
fn first_rows(sql: &str) -> Option<u64> {
    let (query, limit) = sql.rsplit_once(" LIMIT ")?;
    let (head, table) = query.rsplit_once(" FROM t0 AS r")?;
    let other = [
        "SELECT ",
        "count(",
        "sum(",
        "avg(",
        "min(",
        "max(",
        "group_concat(",
        " OVER (",
    ];
    let head = head.strip_prefix("SELECT ")?;
    if !table.bytes().all(|b| b.is_ascii_digit())
        || head.starts_with("DISTINCT ")
        || other.iter().any(|w| head.contains(w))
    {
        return None;
    }
    let (limit, offset) = limit.split_once(" OFFSET ").unwrap_or((limit, "0"));
    Some(
        limit
            .parse::<u64>()
            .ok()?
            .saturating_add(offset.parse().ok()?),
    )
}

impl Transform for SqlStep {
    fn input_names(&mut self, main: &[&str], second: Option<&str>) {
        self.main = main.iter().map(|s| s.to_string()).collect();
        self.second = second.map(str::to_string);
    }

    fn set_control(&mut self, stop: Arc<AtomicBool>, cancel: Option<Arc<AtomicBool>>) {
        self.stop = stop;
        self.cancel = cancel;
    }

    fn explain(&self) -> Option<String> {
        Some(self.how.clone())
    }

    fn second_input(&mut self, schema: &Schema) -> Result<(), DataError> {
        self.sides[1].schema = schema.clone();
        Ok(())
    }

    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        self.sides[0].schema = input.clone();
        self.open().map_err(err)
    }

    fn apply(&mut self, row: Row) -> Result<Outcome, DataError> {
        self.add(0, row)?;
        Ok(Outcome::Hold)
    }

    fn apply_second(&mut self, row: Row) -> Result<(), DataError> {
        self.add(1, row)
    }

    fn finish(&mut self) -> Result<Rows<'_>, DataError> {
        self.load(0)?;
        self.load(1)?;
        if let Some(native) = &mut self.native {
            let watched: Vec<Arc<AtomicBool>> = [&self.stop]
                .into_iter()
                .chain(&self.cancel)
                .cloned()
                .collect();
            match native.prepare(&watched) {
                Ok(()) => {
                    return self.native.as_mut().expect("just used").rows(watched);
                }
                Err(native::Failure::Error(e)) => return Err(e),
                Err(native::Failure::Left) => {
                    let native = self.native.take().expect("just used");
                    self.replay(native)?;
                }
            }
        }
        let mut conn = self.loaded_database()?;
        let dropped = Arc::new(AtomicBool::new(false));
        let watched: Vec<Arc<AtomicBool>> = [&self.stop, &dropped]
            .into_iter()
            .chain(&self.cancel)
            .cloned()
            .collect();
        // Also stops a query that gives no rows for a long time.
        conn.progress_handler(
            10_000,
            Some(move || watched.iter().any(|w| w.load(Ordering::Relaxed))),
        )
        .map_err(|e| err(message(e)))?;
        let (send, rows) = sync_channel(4);
        let select = std::mem::take(&mut self.select);
        let types = std::mem::take(&mut self.types);
        let places = self.places.clone();
        // A statement borrows its connection, so both live on a thread.
        let thread = std::thread::spawn(move || {
            if let Err(e) = read(&conn, &select, &types, &places, &send) {
                let _ = send.send(Err(err(e)));
            }
        });
        Ok(Box::new(Results {
            rows: Some(rows),
            batch: Vec::new().into_iter(),
            dropped,
            thread: Some(thread),
        }))
    }
}

type Batch = Result<Vec<Row>, DataError>;

fn read(
    conn: &Connection,
    select: &str,
    types: &[DataType],
    places: &Places,
    send: &SyncSender<Batch>,
) -> Result<(), String> {
    conn.execute_batch("COMMIT").map_err(message)?;
    let mut statement = conn.prepare(select).map_err(message)?;
    let mut rows = statement.query([]).map_err(message)?;
    let mut batch = Vec::with_capacity(BATCH);
    let mut n = 0;
    while let Some(r) = rows.next().map_err(message)? {
        n += 1;
        let values = types
            .iter()
            .enumerate()
            .map(|(i, ty)| values::from_sql(r.get_ref(i).map_err(message)?, *ty, places))
            .collect::<Result<_, String>>()?;
        batch.push(Row { row: n, values });
        if batch.len() == BATCH
            && send
                .send(Ok(std::mem::replace(&mut batch, Vec::with_capacity(BATCH))))
                .is_err()
        {
            return Ok(());
        }
    }
    let _ = send.send(Ok(batch));
    Ok(())
}

/// The rows of the result as they come from the thread.
struct Results {
    rows: Option<Receiver<Batch>>,
    batch: std::vec::IntoIter<Row>,
    dropped: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Iterator for Results {
    type Item = Result<Row, DataError>;

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            if let Some(r) = self.batch.next() {
                return Some(Ok(r));
            }
            match self.rows.as_ref()?.recv() {
                Ok(Ok(rows)) => self.batch = rows.into_iter(),
                Ok(Err(e)) => {
                    self.rows = None;
                    return Some(Err(e));
                }
                Err(_) => {
                    self.rows = None;
                    // Rows are never dropped in silence.
                    let crashed = self.thread.take().is_some_and(|t| t.join().is_err());
                    return crashed.then(|| Err(err("the query stopped unexpectedly")));
                }
            }
        }
    }
}

impl Drop for Results {
    fn drop(&mut self) {
        self.dropped.store(true, Ordering::Relaxed);
        self.rows = None;
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

#[cfg(test)]
#[path = "../tests/unit/sql_step_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "../tests/unit/sql_native_tests.rs"]
mod native_tests;
