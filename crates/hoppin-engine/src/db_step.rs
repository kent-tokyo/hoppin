//! `db-input` and `db-output` steps: the database driver is async, the
//! pipeline is not, so the database side runs on its own thread and rows
//! cross a bounded channel (memory stays bounded either way).

use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::thread::{self, JoinHandle};

use hoppin_core::data::{
    DataError, Item, Location, RecordSink, RecordSource, Rejected, Row, Schema, Value,
};
use hoppin_core::sql::{
    ColumnType, Dialect, LoadMeta, MergeMode, RunOptions, Step, Target, check_columns, coerce,
    plan_append, plan_append_direct, plan_merge, run_plan,
};
use hoppin_db::{Db, redact_url};

/// Rows in flight between the threads.
const QUEUE: usize = 1024;

enum Msg {
    Begin(Schema),
    Row(Row),
    End,
    Error(String),
}

pub(crate) fn runtime() -> Result<tokio::runtime::Runtime, String> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| format!("cannot start the database runtime: {e}"))
}

pub(crate) async fn connect(url: &str) -> Result<Db, String> {
    Db::connect(url)
        .await
        .map_err(|e| format!("cannot connect to {}: {e}", redact_url(url)))
}

/// `keys` left out: the target's primary key, named as the loaded columns
/// name it (Oracle stores unquoted names in upper case).
async fn primary_key(
    db: &mut Db,
    table: &str,
    columns: &[String],
    mode: MergeMode,
) -> Result<Vec<String>, String> {
    let pk = db
        .primary_key(table)
        .await
        .map_err(|e| format!("cannot read the primary key of {table}: {e}"))?;
    if pk.is_empty() {
        return Err(format!(
            "mode = \"{}\" without `keys` uses the primary key of {table}, but it has none; \
             list the columns that identify a row, for example keys = [\"伝票番号\"]",
            mode.name()
        ));
    }
    pk.iter()
        .map(|k| {
            columns
                .iter()
                .find(|c| *c == k)
                .or_else(|| columns.iter().find(|c| c.eq_ignore_ascii_case(k)))
                .cloned()
                .ok_or_else(|| {
                    format!(
                        "mode = \"{}\" matches rows by the primary key of {table} ({}), \
                         but column {k:?} is not loaded; add it to the rows or set `keys`",
                        mode.name(),
                        pk.join(", ")
                    )
                })
        })
        .collect()
}

/// Sends what a pipeline (or a query) produces to the other thread.
struct SendSink(SyncSender<Msg>);

fn gone() -> DataError {
    DataError::new(Location::default(), "the database side stopped".to_string())
}

impl RecordSink for SendSink {
    fn begin(&mut self, schema: &Schema) -> Result<(), DataError> {
        self.0.send(Msg::Begin(schema.clone())).map_err(|_| gone())
    }

    fn write(&mut self, row: &Row) -> Result<Option<String>, DataError> {
        self.0.send(Msg::Row(row.clone())).map_err(|_| gone())?;
        Ok(None)
    }

    fn finish(&mut self) -> Result<(), DataError> {
        self.0.send(Msg::End).map_err(|_| gone())
    }
}

/// Reads what the other thread sends. A sender that goes away without
/// `End` is an error, so a failed pipeline never commits a partial load.
struct RecvSource {
    rx: Receiver<Msg>,
    schema: Schema,
    name: String,
    /// `db-output`: convert text to the target's column types.
    types: Vec<ColumnType>,
    done: bool,
}

impl RecvSource {
    fn open(rx: Receiver<Msg>, name: String) -> Result<RecvSource, String> {
        match rx.recv() {
            Ok(Msg::Begin(schema)) => Ok(RecvSource {
                rx,
                schema,
                name,
                types: Vec::new(),
                done: false,
            }),
            Ok(Msg::Error(e)) => Err(e),
            _ => Err("the pipeline stopped before sending rows".into()),
        }
    }
}

impl RecordSource for RecvSource {
    fn schema(&self) -> &Schema {
        &self.schema
    }

    fn next_item(&mut self) -> Result<Option<Item>, DataError> {
        if self.done {
            return Ok(None);
        }
        let err = |m: String| DataError::new(Location::file(&self.name), m);
        match self.rx.recv() {
            Ok(Msg::Row(mut row)) => {
                for (i, ty) in self.types.iter().enumerate() {
                    if let Some(Value::Text(t)) = row.values.get(i) {
                        match coerce(*ty, t) {
                            Ok(v) => row.values[i] = v,
                            Err(reason) => {
                                let mut location = Location::file(&self.name).with_row(row.row);
                                location.column = Some(self.schema.fields[i].name.clone());
                                return Ok(Some(Item::Rejected(Rejected {
                                    location,
                                    reason,
                                    raw: row.values.iter().map(ToString::to_string).collect(),
                                })));
                            }
                        }
                    }
                }
                Ok(Some(Item::Row(row)))
            }
            Ok(Msg::End) => {
                self.done = true;
                Ok(None)
            }
            Ok(Msg::Error(e)) => Err(err(e)),
            Ok(Msg::Begin(_)) => Err(err("unexpected second header".into())),
            Err(_) => Err(err("the pipeline stopped; nothing was loaded".into())),
        }
    }

    fn name(&self) -> String {
        self.name.clone()
    }
}

/// `db-input`: streams `query` (or the whole `table`) from the database.
pub fn open_source(
    url: &str,
    query: Option<&str>,
    table: Option<&str>,
    point: Option<crate::checkpoint::Point>,
) -> Result<Box<dyn RecordSource>, String> {
    let (tx, rx) = sync_channel(QUEUE);
    let url = url.to_string();
    let query = query.map(str::to_string);
    let table = table.map(str::to_string);
    let name = table.clone().unwrap_or_else(|| "query".into());
    let since = point.as_ref().and_then(|p| p.since.clone());
    thread::spawn(move || {
        let result = runtime().and_then(|rt| {
            rt.block_on(async {
                let mut db = connect(&url).await?;
                let sql = match (&query, &table) {
                    (Some(q), _) => q.clone(),
                    (None, Some(t)) => db.select_all(t),
                    (None, None) => unreachable!("checked when parsing"),
                };
                // Only the rows after the last checkpoint.
                let sql = match &since {
                    Some(m) => {
                        let d = db.dialect();
                        format!(
                            "SELECT * FROM ({sql}) hoppin_since WHERE {}",
                            m.condition(&d.quote_ident(&m.column), |v| d.quote_str(v))
                        )
                    }
                    None => sql,
                };
                db.copy_query(&sql, &mut SendSink(tx.clone()))
                    .await
                    .map_err(|e| e.to_string())
            })
        });
        if let Err(e) = result {
            let _ = tx.send(Msg::Error(e));
        }
    });
    let source = RecvSource::open(rx, name)?;
    let Some(point) = point else {
        return Ok(Box::new(source));
    };
    let Some(column) = source.schema.index_of(&point.column) else {
        let names: Vec<&str> = source.schema.names().collect();
        let hint = crate::suggest::closest(&point.column, names.iter().copied())
            .map(|c| format!(" (did you mean `{c}`?)"))
            .unwrap_or_default();
        return Err(format!(
            "incremental column `{}` is not in the result{hint}; columns: {}",
            point.column,
            names.join(", ")
        ));
    };
    Ok(Box::new(Watch {
        inner: source,
        column,
        point,
    }))
}

/// Notes the highest value of the incremental column while rows pass.
struct Watch {
    inner: RecvSource,
    column: usize,
    point: crate::checkpoint::Point,
}

impl RecordSource for Watch {
    fn schema(&self) -> &Schema {
        self.inner.schema()
    }

    fn next_item(&mut self) -> Result<Option<Item>, DataError> {
        let item = self.inner.next_item()?;
        if let Some(Item::Row(r)) = &item
            && let Some(v) = r.values.get(self.column)
        {
            self.point.see(v);
        }
        Ok(item)
    }

    fn name(&self) -> String {
        self.inner.name()
    }
}

fn load_id() -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    format!(
        "hoppin-run-{}-{:08x}",
        now.as_secs(),
        now.subsec_nanos() ^ std::process::id()
    )
}

fn history_table(table: &str) -> String {
    match table.rsplit_once('.') {
        Some((prefix, _)) => format!("{prefix}.hoppin_load_history"),
        None => "hoppin_load_history".into(),
    }
}

/// `db-output`: adds the rows it is given to `table`, in one transaction
/// that commits only on [`DbWriter::commit`] (with `truncate`, the old rows
/// are deleted in the same transaction). Values are converted to the column
/// types (`12,000`, `▲300`, `令和8年11月4日`); a value that does not fit stops
/// the load and rolls it back, so the table keeps its rows. Dropping the
/// writer without committing rolls back.
/// How `db-output` writes: add rows (optionally after deleting all), or
/// upsert / update / delete by key.
#[derive(Debug, Clone, Default)]
pub struct Write {
    pub truncate: bool,
    pub mode: Option<MergeMode>,
    pub keys: Vec<String>,
    pub update: Vec<String>,
}

pub struct DbWriter {
    tx: Option<SyncSender<Msg>>,
    handle: JoinHandle<Result<u64, String>>,
}

impl DbWriter {
    pub fn start(url: &str, table: &str, how: Write, source_name: &str) -> DbWriter {
        let (tx, rx) = sync_channel(QUEUE);
        let (url, table, source_name) =
            (url.to_string(), table.to_string(), source_name.to_string());
        let handle = thread::spawn(move || {
            let rt = runtime()?;
            rt.block_on(load(url, table, how, source_name, rx))
        });
        DbWriter {
            tx: Some(tx),
            handle,
        }
    }

    fn send(&mut self, m: Msg) -> Result<(), String> {
        let tx = self.tx.as_ref().ok_or("the load is finished")?;
        if tx.send(m).is_ok() {
            return Ok(());
        }
        // The database side stopped: its reason is the one to report.
        self.tx = None;
        Err("the database side stopped".into())
    }

    pub fn begin(&mut self, schema: &Schema) -> Result<(), String> {
        self.send(Msg::Begin(schema.clone()))
    }

    pub fn write(&mut self, row: Row) -> Result<(), String> {
        self.send(Msg::Row(row))
    }

    /// The reason the database side stopped, after a failed `write`.
    pub fn failure(self) -> String {
        drop(self.tx);
        match self.handle.join() {
            Ok(Err(e)) => e,
            Ok(Ok(_)) => "the database side stopped".into(),
            Err(_) => "the database side crashed".into(),
        }
    }

    /// Ends the rows and commits; returns the rows loaded.
    pub fn commit(mut self) -> Result<u64, String> {
        if let Err(e) = self.send(Msg::End) {
            let _ = e;
            return Err(self.failure());
        }
        drop(self.tx.take());
        self.handle
            .join()
            .map_err(|_| "the database side crashed".to_string())?
    }

    /// Rolls back (nothing is loaded).
    pub fn abort(mut self) {
        drop(self.tx.take());
        let _ = self.handle.join();
    }
}

async fn load(
    url: String,
    table: String,
    how: Write,
    source_name: String,
    rx: Receiver<Msg>,
) -> Result<u64, String> {
    let mut db = connect(&url).await?;
    let types = db
        .column_types(&table)
        .await
        .map_err(|e| format!("cannot read the columns of {table}: {e}"))?;
    if types.is_empty() {
        return Err(format!(
            "table {table} not found; create it first (db-output adds rows to an existing table)"
        ));
    }
    let mut source = RecvSource::open(rx, source_name.clone())?;
    let columns: Vec<String> = source
        .schema
        .fields
        .iter()
        .map(|f| f.name.clone())
        .collect();
    let names: Vec<String> = types.iter().map(|(n, _)| n.clone()).collect();
    let d = db.dialect();
    check_columns(&table, &columns, &names, d == Dialect::Postgres)?;
    source.types = columns
        .iter()
        .map(|c| {
            types
                .iter()
                .find(|(n, _)| n == c)
                .or_else(|| types.iter().find(|(n, _)| n.eq_ignore_ascii_case(c)))
                .map_or(ColumnType::Other, |(_, t)| *t)
        })
        .collect();
    let target = Target {
        table: table.clone(),
        columns,
        history_table: history_table(&table),
        sum_columns: Vec::new(),
        max_change: None,
    };
    let mut meta = LoadMeta::new(load_id());
    meta.source_files = vec![source_name];
    // Adding rows: straight into the table inside the transaction (about
    // twice as fast as staging them first). Replacing every row: stage first,
    // so the old rows are deleted and the new ones copied in one short step
    // (inserting next to a million just-deleted keys is slow in InnoDB).
    let plan = if let Some(mode) = how.mode {
        let keys = if how.keys.is_empty() {
            primary_key(&mut db, &table, &target.columns, mode).await?
        } else {
            how.keys.clone()
        };
        plan_merge(d, &target, &meta, mode, &keys, &how.update).map_err(|e| e.to_string())?
    } else if how.truncate {
        let mut plan = plan_append(d, &target, &meta).map_err(|e| e.to_string())?;
        let at = plan
            .steps
            .iter()
            .position(|s| matches!(s, Step::Begin(_)))
            .expect("an append plan opens a transaction");
        plan.steps.insert(
            at + 1,
            Step::Sql(format!("DELETE FROM {}", d.quote_name(&table))),
        );
        plan
    } else {
        plan_append_direct(d, &target, &meta, false).map_err(|e| e.to_string())?
    };
    run_plan(&mut db, &plan, &mut source, RunOptions::default())
        .await
        .map(|r| r.rows)
        .map_err(|e| e.to_string())
}
