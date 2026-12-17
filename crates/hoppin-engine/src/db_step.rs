//! `db-input` and `db-output` steps: the database driver is async, the
//! pipeline is not, so the database side runs on its own thread and rows
//! cross a bounded channel (memory stays bounded either way).

use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::thread::{self, JoinHandle};

use hoppin_core::data::{
    DataError, Item, Location, RecordSink, RecordSource, Rejected, Row, Schema, Value,
};
use hoppin_core::sql::{
    ColumnType, Dialect, LoadMeta, RunOptions, Step, Target, check_columns, coerce, plan_append,
    run_plan,
};
use hoppin_db::{Db, redact_url};

use crate::{Pipeline, RunReport};

/// Rows in flight between the threads.
const QUEUE: usize = 1024;

enum Msg {
    Begin(Schema),
    Row(Row),
    End,
    Error(String),
}

fn runtime() -> Result<tokio::runtime::Runtime, String> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| format!("cannot start the database runtime: {e}"))
}

async fn connect(url: &str) -> Result<Db, String> {
    Db::connect(url)
        .await
        .map_err(|e| format!("cannot connect to {}: {e}", redact_url(url)))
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
) -> Result<Box<dyn RecordSource>, String> {
    let (tx, rx) = sync_channel(QUEUE);
    let url = url.to_string();
    let query = query.map(str::to_string);
    let table = table.map(str::to_string);
    let name = table.clone().unwrap_or_else(|| "query".into());
    thread::spawn(move || {
        let result = runtime().and_then(|rt| {
            rt.block_on(async {
                let mut db = connect(&url).await?;
                let sql = match (&query, &table) {
                    (Some(q), _) => q.clone(),
                    (None, Some(t)) => db.select_all(t),
                    (None, None) => unreachable!("checked when parsing"),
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
    Ok(Box::new(RecvSource::open(rx, name)?))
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

/// `db-output`: runs `pipeline` and adds its rows to `table` in one
/// transaction (with `truncate`, the old rows are deleted in the same
/// transaction). Values are converted to the column types (`12,000`,
/// `▲300`, `令和8年11月4日`); a value that does not fit stops the load
/// before the table is touched. Returns the pipeline's report.
pub fn run_into(
    pipeline: Pipeline<'_>,
    url: &str,
    table: &str,
    truncate: bool,
    pipeline_name: &str,
) -> Result<RunReport, String> {
    let (tx, rx) = sync_channel(QUEUE);
    let (url, table, source_name) = (
        url.to_string(),
        table.to_string(),
        pipeline_name.to_string(),
    );
    let db_side: JoinHandle<Result<u64, String>> = thread::spawn(move || {
        let rt = runtime()?;
        rt.block_on(async {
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
            let columns: Vec<String> =
                source.schema.fields.iter().map(|f| f.name.clone()).collect();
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
            let mut plan = plan_append(d, &target, &meta).map_err(|e| e.to_string())?;
            if truncate {
                let at = plan
                    .steps
                    .iter()
                    .position(|s| matches!(s, Step::Begin(_)))
                    .expect("an append plan opens a transaction");
                plan.steps
                    .insert(at + 1, Step::Sql(format!("DELETE FROM {}", d.quote_name(&table))));
            }
            run_plan(&mut db, &plan, &mut source, RunOptions::default())
                .await
                .map(|r| r.rows)
                .map_err(|e| e.to_string())
        })
    });
    let mut sink = SendSink(tx);
    let piped = pipeline.run(&mut sink);
    drop(sink);
    let loaded = db_side
        .join()
        .map_err(|_| "the database side crashed".to_string())?;
    match (piped, loaded) {
        // The pipeline only saw "stopped": the database has the reason.
        (Err(e), Err(d)) if e.message == gone().message => Err(d),
        (Err(e), _) => Err(e.to_string()),
        (Ok(_), Err(d)) => Err(d),
        (Ok(report), Ok(_)) => Ok(report),
    }
}
