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

/// Batches in flight between the threads.
const QUEUE: usize = 4;
/// Rows sent together: one hand-over per row made each row wake the other
/// thread.
const BATCH: usize = 256;

enum Msg {
    Begin(Schema),
    Rows(Vec<Row>),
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
struct SendSink {
    tx: SyncSender<Msg>,
    rows: Vec<Row>,
}

impl SendSink {
    fn new(tx: SyncSender<Msg>) -> SendSink {
        SendSink {
            tx,
            rows: Vec::with_capacity(BATCH),
        }
    }
}

fn gone() -> DataError {
    DataError::new(Location::default(), "the database side stopped".to_string())
}

impl RecordSink for SendSink {
    fn begin(&mut self, schema: &Schema) -> Result<(), DataError> {
        self.tx.send(Msg::Begin(schema.clone())).map_err(|_| gone())
    }

    fn write(&mut self, row: &Row) -> Result<Option<String>, DataError> {
        self.rows.push(row.clone());
        if self.rows.len() == BATCH {
            let rows = std::mem::replace(&mut self.rows, Vec::with_capacity(BATCH));
            self.tx.send(Msg::Rows(rows)).map_err(|_| gone())?;
        }
        Ok(None)
    }

    fn finish(&mut self) -> Result<(), DataError> {
        if !self.rows.is_empty() {
            let rows = std::mem::take(&mut self.rows);
            self.tx.send(Msg::Rows(rows)).map_err(|_| gone())?;
        }
        self.tx.send(Msg::End).map_err(|_| gone())
    }
}

/// Reads what the other thread sends. A sender that goes away without
/// `End` is an error, so a failed pipeline never commits a partial load.
struct RecvSource {
    rx: Receiver<Msg>,
    /// The rest of the batch being read.
    rows: std::vec::IntoIter<Row>,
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
                rows: Vec::new().into_iter(),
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
        let mut next = self.rows.next();
        while next.is_none() {
            match self.rx.recv() {
                Ok(Msg::Rows(rows)) => {
                    self.rows = rows.into_iter();
                    next = self.rows.next();
                }
                Ok(Msg::End) => {
                    self.done = true;
                    return Ok(None);
                }
                Ok(Msg::Error(e)) => return Err(err(e)),
                Ok(Msg::Begin(_)) => return Err(err("unexpected second header".into())),
                Err(_) => return Err(err("the pipeline stopped; nothing was loaded".into())),
            }
        }
        match next {
            Some(mut row) => {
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
            None => unreachable!("the loop above stops at a row"),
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
    if url == "snowflake://" {
        let sql = match (query, table) {
            (Some(query), _) => query.to_string(),
            (None, Some(table)) => format!(
                "SELECT * FROM {}",
                hoppin_snowflake::replace::quote_name(table)
            ),
            (None, None) => return Err("Snowflake input needs a query or table".into()),
        };
        let name = table.unwrap_or("Snowflake query").to_string();
        let table = table.map(str::to_string);
        let point_db = point.clone();
        let (tx, rx) = sync_channel(QUEUE);
        thread::spawn(move || {
            let result = runtime().and_then(|rt| rt.block_on(async {
                use hoppin_snowflake::Executor;
                use hoppin_snowflake::replace::{quote_ident, quote_name, quote_str};
                let config = hoppin_snowflake::SnowflakeConfig::from_env().map_err(|e| e.to_string())?;
                let mut session = hoppin_snowflake::connect(&config).await.map_err(|e| e.to_string())?;
                let mut checkpoint_columns = Vec::new();
                let sql = if let Some(point) = &point_db {
                    if point.key().is_empty() && point.settings.lookback.is_none()
                        && let Some(table) = &table {
                        let sql = format!("SHOW PRIMARY KEYS IN TABLE {} ->> SELECT \"column_name\" FROM $1 ORDER BY \"key_sequence\"", quote_name(table));
                        let keys = session.query_strings(&sql).await
                            .map_err(|e| format!("cannot read Snowflake primary key: {e}"))?
                            .ok_or("Snowflake did not return primary key metadata")?;
                        point.default_key(keys);
                    }
                    if let Some(warning) = point.no_key_warning(table.as_deref()) { eprintln!("warning: {warning}"); }
                    validate_snowflake_checkpoint(point)?;
                    checkpoint_columns.push(point.column().to_string());
                    checkpoint_columns.extend(point.key());
                    let condition = point.condition(quote_ident, |value, kind| {
                        use crate::checkpoint::Kind;
                        match kind {
                            Kind::Date => format!("TO_DATE({})", quote_str(value)),
                            Kind::Timestamp => format!("TO_TIMESTAMP_NTZ({})", quote_str(value)),
                            _ => quote_str(value),
                        }
                    }, |expression| format!("COLLATE({expression}, 'utf8')"))?;
                    match condition { Some(condition) => format!("SELECT * FROM ({sql}) hoppin_since WHERE {condition}"), None => sql }
                } else { sql };
                session.copy_query_incremental(&sql, &mut SendSink::new(tx.clone()), &checkpoint_columns).await.map_err(|e| e.to_string())?;
                Ok(())
            }));
            if let Err(error) = result {
                let _ = tx.send(Msg::Error(error));
            }
        });
        return watch_source(RecvSource::open(rx, name)?, point, true);
    }
    let (tx, rx) = sync_channel(QUEUE);
    let url = url.to_string();
    let query = query.map(str::to_string);
    let table = table.map(str::to_string);
    let name = table.clone().unwrap_or_else(|| "query".into());
    let point_db = point.clone();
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
                let sql = match &point_db {
                    Some(p) => {
                        // Rows with the same value are told apart by the
                        // table's primary key when no key was given.
                        if p.key().is_empty()
                            && p.settings.lookback.is_none()
                            && let Some(t) = &table
                        {
                            // Not fatal: without one, `>` on the column alone.
                            p.default_key(db.primary_key(t).await.unwrap_or_default());
                        }
                        if let Some(w) = p.no_key_warning(table.as_deref()) {
                            eprintln!("warning: {w}");
                        }
                        let d = db.dialect();
                        let lit = |v: &str, kind: crate::checkpoint::Kind| {
                            use crate::checkpoint::Kind;
                            // Oracle does not read ISO text as a date.
                            match (d, kind) {
                                (Dialect::Oracle, Kind::Date) => format!("DATE {}", d.quote_str(v)),
                                (Dialect::Oracle, Kind::Timestamp) => {
                                    format!("TIMESTAMP {}", d.quote_str(v))
                                }
                                _ => d.quote_str(v),
                            }
                        };
                        if d.text_order_utf16() {
                            p.utf16_text();
                        }
                        match p.condition(|c| d.quote_ident(c), lit, |e| d.binary_text(e))? {
                            Some(cond) => {
                                format!("SELECT * FROM ({sql}) hoppin_since WHERE {cond}")
                            }
                            None => sql,
                        }
                    }
                    None => sql,
                };
                db.copy_query(&sql, &mut SendSink::new(tx.clone()))
                    .await
                    .map_err(|e| e.to_string())
            })
        });
        if let Err(e) = result {
            let _ = tx.send(Msg::Error(e));
        }
    });
    watch_source(RecvSource::open(rx, name)?, point, false)
}

fn validate_snowflake_checkpoint(point: &crate::checkpoint::Point) -> Result<(), String> {
    use crate::checkpoint::Kind;
    let Some(mark) = &point.since else {
        return Ok(());
    };
    let number_is_safe =
        |kind: Kind, value: &str| kind != Kind::Number || Value::decimal(value).is_some();
    if !number_is_safe(mark.kind, &mark.value)
        || mark.key.iter().any(|key| {
            key.value
                .as_deref()
                .is_some_and(|v| !number_is_safe(key.kind, v))
        })
    {
        return Err("invalid numeric value in the Snowflake checkpoint".into());
    }
    let keys = point.key();
    if point.settings.lookback.is_none()
        && !keys.is_empty()
        && (mark.key.len() != keys.len()
            || mark
                .key
                .iter()
                .zip(&keys)
                .any(|(saved, expected)| saved.column != *expected || saved.value.is_none()))
    {
        return Err(
            "the Snowflake checkpoint has missing or changed keys; run with --full to rebuild it"
                .into(),
        );
    }
    Ok(())
}

fn watch_source(
    source: RecvSource,
    point: Option<crate::checkpoint::Point>,
    require_key_non_null: bool,
) -> Result<Box<dyn RecordSource>, String> {
    let Some(point) = point else {
        return Ok(Box::new(source));
    };
    let names: Vec<&str> = source.schema.names().collect();
    let find = |what: &str, col: &str| -> Result<usize, String> {
        if let Some(i) = source.schema.index_of(col) {
            return Ok(i);
        }
        // Oracle names unquoted columns in upper case.
        if let Some(i) = names.iter().position(|n| n.eq_ignore_ascii_case(col)) {
            return Ok(i);
        }
        let hint = crate::suggest::closest(col, names.iter().copied())
            .map(|c| format!(" (did you mean `{c}`?)"))
            .unwrap_or_default();
        Err(format!(
            "{what} `{col}` is not in the result{hint}; columns: {}",
            names.join(", ")
        ))
    };
    let column = find("incremental column", point.column())?;
    let key = point
        .key()
        .iter()
        .map(|k| find("incremental-key column", k))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(Box::new(Watch {
        inner: source,
        column,
        key,
        point,
        require_key_non_null,
    }))
}

/// Notes the last row (by the incremental column, then the key) while rows
/// pass.
struct Watch {
    inner: RecvSource,
    column: usize,
    key: Vec<usize>,
    point: crate::checkpoint::Point,
    require_key_non_null: bool,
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
            let key: Vec<Value> = self
                .key
                .iter()
                .map(|&i| r.values.get(i).cloned().unwrap_or(Value::Null))
                .collect();
            if self.require_key_non_null && !v.is_null() && key.iter().any(Value::is_null) {
                return Err(DataError::new(
                    Location::file(&self.inner.name).with_row(r.row),
                    "a Snowflake incremental key is NULL; use non-NULL keys to avoid missing rows",
                ));
            }
            self.point.see(v, key);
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
    /// Rows not sent yet.
    rows: Vec<Row>,
    handle: JoinHandle<Result<u64, String>>,
    /// The database side has loaded everything and waits to commit.
    ready: Receiver<()>,
    /// Tells the database side to commit (dropped: roll back).
    go: Option<SyncSender<()>>,
    prepared: bool,
    url: String,
}

impl DbWriter {
    pub fn start(url: &str, table: &str, how: Write, source_name: &str) -> DbWriter {
        let (tx, rx) = sync_channel(QUEUE);
        let (ready_tx, ready) = sync_channel(1);
        let (go, go_rx) = sync_channel(1);
        let (url_, table, source_name) =
            (url.to_string(), table.to_string(), source_name.to_string());
        let handle = thread::spawn(move || {
            let rt = runtime()?;
            let gate = Gate {
                ready: ready_tx,
                go: go_rx,
            };
            rt.block_on(load(url_, table, how, source_name, rx, gate))
        });
        DbWriter {
            tx: Some(tx),
            rows: Vec::with_capacity(BATCH),
            handle,
            ready,
            go: Some(go),
            prepared: false,
            url: url.to_string(),
        }
    }

    /// A SQLite file allows one writer at a time: a second output into the
    /// same file cannot prepare while this one waits to commit.
    pub fn shares_writer_with(&self, other: &DbWriter) -> bool {
        let file = |u: &str| {
            u.strip_prefix("sqlite:").map(|f| {
                f.trim_start_matches("//")
                    .split('?')
                    .next()
                    .unwrap_or("")
                    .to_string()
            })
        };
        matches!((file(&self.url), file(&other.url)), (Some(a), Some(b)) if a == b)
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
        self.rows.push(row);
        if self.rows.len() == BATCH {
            let rows = std::mem::replace(&mut self.rows, Vec::with_capacity(BATCH));
            self.send(Msg::Rows(rows))?;
        }
        Ok(())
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

    /// Ends the rows and waits until the database side has done everything
    /// but the COMMIT (loading, checks, merging), so that a run with
    /// several outputs finds a missing table or a duplicate key before any
    /// output commits.
    pub fn prepare(&mut self) -> Result<(), String> {
        if self.prepared {
            return Ok(());
        }
        let rows = std::mem::take(&mut self.rows);
        if (rows.is_empty() || self.send(Msg::Rows(rows)).is_ok()) && self.send(Msg::End).is_ok() {
            drop(self.tx.take());
            if self.ready.recv().is_ok() {
                self.prepared = true;
                return Ok(());
            }
        }
        // The database side stopped: its reason is the one to report.
        self.tx = None;
        self.go = None;
        Err(String::new())
    }

    /// Ends the rows and commits; returns the rows loaded.
    pub fn commit(mut self) -> Result<u64, String> {
        if self.prepare().is_err() {
            return Err(self.failure());
        }
        if let Some(go) = self.go.take() {
            let _ = go.send(());
        }
        self.handle
            .join()
            .map_err(|_| "the database side crashed".to_string())?
    }

    /// Rolls back (nothing is loaded).
    pub fn abort(mut self) {
        drop(self.tx.take());
        drop(self.go.take());
        let _ = self.handle.join();
    }
}

/// The database side's half of [`DbWriter::prepare`].
struct Gate {
    ready: SyncSender<()>,
    go: Receiver<()>,
}

async fn load(
    url: String,
    table: String,
    how: Write,
    source_name: String,
    rx: Receiver<Msg>,
    gate: Gate,
) -> Result<u64, String> {
    if url == "snowflake://" {
        return load_snowflake(table, how, source_name, rx, gate).await;
    }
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
    // Everything up to the COMMIT, then wait for the other outputs.
    let mut head = plan.clone();
    let tail = match head.steps.iter().position(|s| matches!(s, Step::Commit)) {
        Some(at) => head.steps.split_off(at),
        None => Vec::new(),
    };
    let rows = run_plan(&mut db, &head, &mut source, RunOptions::default())
        .await
        .map(|r| r.rows)
        .map_err(|e| e.to_string())?;
    let go = gate.ready.send(()).is_ok() && gate.go.recv().is_ok();
    if !go {
        let _ = db.execute(d.rollback()).await;
        return Err("another output failed; nothing was loaded".into());
    }
    let tail = hoppin_core::sql::Plan {
        steps: tail,
        ..plan
    };
    run_plan(&mut db, &tail, &mut source, RunOptions::default())
        .await
        .map_err(|e| e.to_string())?;
    Ok(rows)
}

/// Load into a session-local staging table before preparing the transaction.
async fn load_snowflake(
    table: String,
    how: Write,
    source_name: String,
    rx: Receiver<Msg>,
    gate: Gate,
) -> Result<u64, String> {
    use hoppin_snowflake::Executor;
    use hoppin_snowflake::replace::{quote_ident, quote_name};
    if how.mode.is_some() {
        return Err("Snowflake key-based output modes are not supported yet".into());
    }
    let mut source = RecvSource::open(rx, source_name)?;
    let columns: Vec<String> = source
        .schema
        .fields
        .iter()
        .map(|f| f.name.clone())
        .collect();
    if columns.is_empty() || columns.len() > 16000 {
        return Err("Snowflake output needs between 1 and 16000 columns".into());
    }
    let config = hoppin_snowflake::SnowflakeConfig::from_env().map_err(|e| e.to_string())?;
    let mut session = hoppin_snowflake::connect(&config)
        .await
        .map_err(|e| e.to_string())?;
    hoppin_snowflake::check_target_columns(&mut session, &table, &columns).await?;
    let target = quote_name(&table);
    let stage_name = format!("HOPPIN_STAGE_{:016X}", fastrand::u64(..));
    if table.rsplit('.').next() == Some(stage_name.as_str()) {
        return Err("staging table matches output table".into());
    }
    let stage = quote_ident(&stage_name);
    session
        .execute(&format!("CREATE TEMPORARY TABLE {stage} LIKE {target}"))
        .await
        .map_err(|e| e.to_string())?;
    let names = columns
        .iter()
        .map(|c| quote_ident(c))
        .collect::<Vec<_>>()
        .join(", ");
    let width = columns.len();
    let batch_size = (16000 / width).min(500);
    let placeholders = format!("({})", vec!["?"; width].join(", "));
    let mut batch = Vec::new();
    let mut batch_rows = 0usize;
    let mut count = 0u64;
    loop {
        let item = source.next_item().map_err(|e| e.to_string())?;
        let done = item.is_none();
        match item {
            Some(Item::Row(row)) => {
                if row.values.len() != width {
                    return Err(format!(
                        "row {} has {} values, expected {width}",
                        row.row,
                        row.values.len()
                    ));
                }
                batch.extend(row.values.into_iter().map(|v| match v {
                    Value::Null => None,
                    other => Some(other.to_string()),
                }));
                batch_rows += 1;
            }
            Some(Item::Rejected(row)) => return Err(row.reason),
            None => {}
        }
        if batch_rows > 0 && (batch_rows == batch_size || done) {
            let sql = format!(
                "INSERT INTO {stage} ({names}) VALUES {}",
                vec![placeholders.as_str(); batch_rows].join(", ")
            );
            session
                .execute_bound(&sql, std::mem::take(&mut batch))
                .await
                .map_err(|e| e.to_string())?;
            count += batch_rows as u64;
            batch_rows = 0;
        }
        if done {
            break;
        }
    }
    session
        .execute("BEGIN TRANSACTION")
        .await
        .map_err(|e| e.to_string())?;
    let result = async {
        if how.truncate {
            session
                .execute(&format!("DELETE FROM {target}"))
                .await
                .map_err(|e| e.to_string())?;
        }
        session
            .execute(&format!(
                "INSERT INTO {target} ({names}) SELECT {names} FROM {stage}"
            ))
            .await
            .map_err(|e| e.to_string())?;
        if gate.ready.send(()).is_err() || gate.go.recv().is_err() {
            return Err("another output failed; nothing was loaded".into());
        }
        session.execute("COMMIT").await.map_err(|e| e.to_string())?;
        Ok(count)
    }
    .await;
    if result.is_err() {
        let _ = session.execute("ROLLBACK").await;
    }
    result
}

#[cfg(test)]
mod snowflake_input_tests {
    use super::*;

    #[test]
    fn snowflake_rejects_invalid_checkpoint_keys_and_numbers() {
        use crate::checkpoint::{Kind, Mark, Point, Saved, Settings};
        let settings = Settings {
            column: "V".into(),
            key: vec!["ID".into()],
            ..Settings::default()
        };
        let mark = Mark {
            column: "V".into(),
            value: "1; DROP TABLE X".into(),
            kind: Kind::Number,
            key: Vec::new(),
        };
        assert!(
            validate_snowflake_checkpoint(&Point::new("input", settings.clone(), Some(mark)))
                .unwrap_err()
                .contains("invalid numeric")
        );
        let mark = Mark {
            column: "V".into(),
            value: "1".into(),
            kind: Kind::Number,
            key: vec![Saved {
                column: "ID".into(),
                value: None,
                kind: Kind::Number,
            }],
        };
        assert!(
            validate_snowflake_checkpoint(&Point::new("input", settings, Some(mark)))
                .unwrap_err()
                .contains("missing or changed keys")
        );
    }

    #[test]
    fn live_snowflake_incremental_checkpoints() {
        use crate::checkpoint::{Point, Settings};
        use hoppin_snowflake::Executor;
        if std::env::var("HOPPIN_TEST_SNOWFLAKE").as_deref() != Ok("1") {
            return;
        }
        let config = hoppin_snowflake::SnowflakeConfig::from_env().unwrap();
        let table = format!("HOPPIN_CHECKPOINT_TEST_{:016X}", fastrand::u64(..));
        struct Cleanup {
            config: hoppin_snowflake::SnowflakeConfig,
            table: String,
            dir: std::path::PathBuf,
        }
        impl Drop for Cleanup {
            fn drop(&mut self) {
                if let Ok(rt) = runtime() {
                    rt.block_on(async {
                        if let Ok(mut s) = hoppin_snowflake::connect(&self.config).await {
                            let _ = s
                                .execute(&format!("DROP TABLE IF EXISTS {}", self.table))
                                .await;
                        }
                    });
                }
                let _ = std::fs::remove_dir_all(&self.dir);
            }
        }
        let dir = std::env::temp_dir().join(format!(
            "hoppin-incremental-{}-{:016X}",
            std::process::id(),
            fastrand::u64(..)
        ));
        std::fs::create_dir(&dir).unwrap();
        let _cleanup = Cleanup {
            config: config.clone(),
            table: table.clone(),
            dir: dir.clone(),
        };
        let rt = runtime().unwrap();
        let mut session = rt.block_on(hoppin_snowflake::connect(&config)).unwrap();
        rt.block_on(session.execute(&format!("CREATE TABLE {table} (ID NUMBER(38,0) PRIMARY KEY, TS TIMESTAMP_NTZ(9), LABEL VARCHAR COLLATE 'en-ci')"))).unwrap();
        rt.block_on(session.execute(&format!("INSERT INTO {table} VALUES (99999999999999999999999999999, '2026-12-19 10:00:00.123456789', 'B'), (100000000000000000000000000000, '2026-12-19 10:00:00.123456789', 'a')"))).unwrap();
        let settings = Settings {
            column: "TS".into(),
            ..Settings::default()
        };
        let first = Point::new("input", settings.clone(), None);
        let mut source =
            open_source("snowflake://", None, Some(&table), Some(first.clone())).unwrap();
        while source.next_item().unwrap().is_some() {}
        let mark = first.next().unwrap();
        assert_eq!(mark.value, "2026-12-19 10:00:00.123456789");
        assert_eq!(
            mark.key[0].value.as_deref(),
            Some("100000000000000000000000000000")
        );
        rt.block_on(session.execute(&format!("INSERT INTO {table} VALUES (200000000000000000000000000000, '2026-12-19 10:00:00.123456789', 'C'), (1, '2026-12-19 10:00:01.123456789', 'D')"))).unwrap();
        let second = Point::new("input", settings, Some(mark));
        let mut source =
            open_source("snowflake://", None, Some(&table), Some(second.clone())).unwrap();
        let mut count = 0;
        while source.next_item().unwrap().is_some() {
            count += 1;
        }
        assert_eq!(count, 2);
        assert_eq!(
            second.next().unwrap().value,
            "2026-12-19 10:00:01.123456789"
        );

        let lookback_mark = second.next().unwrap();
        let lookback = Point::new(
            "input",
            Settings {
                column: "TS".into(),
                lookback: Some(crate::checkpoint::Lookback::Seconds(2)),
                ..Settings::default()
            },
            Some(lookback_mark),
        );
        let mut source = open_source("snowflake://", None, Some(&table), Some(lookback)).unwrap();
        let mut rows = 0;
        while source.next_item().unwrap().is_some() {
            rows += 1;
        }
        assert_eq!(rows, 4);
        let dates = Point::new(
            "input",
            Settings {
                column: "D".into(),
                ..Settings::default()
            },
            None,
        );
        let mut source = open_source(
            "snowflake://",
            Some("SELECT TO_DATE('2026-12-19') AS D"),
            None,
            Some(dates.clone()),
        )
        .unwrap();
        while source.next_item().unwrap().is_some() {}
        let date_mark = dates.next().unwrap();
        assert_eq!(date_mark.kind, crate::checkpoint::Kind::Date);
        assert_eq!(date_mark.value, "2026-12-19");
        let text_mark = crate::checkpoint::Mark {
            column: "LABEL".into(),
            value: "B".into(),
            kind: crate::checkpoint::Kind::Text,
            key: vec![crate::checkpoint::Saved {
                column: "ID".into(),
                value: Some("0".into()),
                kind: crate::checkpoint::Kind::Number,
            }],
        };
        let text_point = Point::new(
            "input",
            Settings {
                column: "LABEL".into(),
                key: vec!["ID".into()],
                ..Settings::default()
            },
            Some(text_mark),
        );
        let mut source = open_source("snowflake://", None, Some(&table), Some(text_point)).unwrap();
        let mut labels = Vec::new();
        while let Some(item) = source.next_item().unwrap() {
            if let Item::Row(row) = item {
                labels.push(row.values[2].to_string());
            }
        }
        assert!(
            labels.contains(&"a".to_string()),
            "binary order must include lower-case a after B: {labels:?}"
        );
        let null_key = Point::new(
            "input",
            Settings {
                column: "TS".into(),
                key: vec!["ID".into()],
                ..Settings::default()
            },
            None,
        );
        let mut source = open_source(
            "snowflake://",
            Some("SELECT NULL::NUMBER AS ID, CURRENT_TIMESTAMP()::TIMESTAMP_NTZ AS TS"),
            None,
            Some(null_key),
        )
        .unwrap();
        assert!(
            source
                .next_item()
                .unwrap_err()
                .to_string()
                .contains("key is NULL")
        );
        let unsupported = Point::new(
            "input",
            Settings {
                column: "TS".into(),
                ..Settings::default()
            },
            None,
        );
        assert!(
            matches!(open_source("snowflake://", Some("SELECT CURRENT_TIMESTAMP() AS TS"), None, Some(unsupported)), Err(error) if error.contains("unsupported Snowflake type"))
        );
        let output = dir.join("out.csv");
        let state = dir.join("checkpoint.json");
        let text = format!(
            r#"
format = 1
[[steps]]
name = "input"
type = "db-input"
url = "snowflake://"
table = "{table}"
incremental = "TS"
[[steps]]
name = "output"
type = "csv-output"
file = {:?}
"#,
            output.to_string_lossy()
        );
        let def = crate::definition::parse(&text).unwrap();
        let opts = crate::runner::RunOptions {
            state_file: Some(state.clone()),
            ..Default::default()
        };
        crate::runner::run(&def, &opts).unwrap();
        assert!(state.exists());
        rt.block_on(session.execute(&format!(
            "INSERT INTO {table} VALUES (2, '2026-12-19 10:00:02', 'E')"
        )))
        .unwrap();
        crate::runner::run(&def, &opts).unwrap();
        let csv = std::fs::read_to_string(output).unwrap();
        assert!(csv.contains(",E"), "{csv}");
        assert!(!csv.contains(",D"), "{csv}");
        let failed_output = dir.join("kept.csv");
        let failed_state = dir.join("failed.json");
        std::fs::write(&failed_output, "old output").unwrap();
        let bad = format!(
            r#"
format = 1
[[steps]]
name = "input"
type = "db-input"
url = "snowflake://"
query = "SELECT NULL::NUMBER AS ID, CURRENT_TIMESTAMP()::TIMESTAMP_NTZ AS TS"
incremental = "TS"
incremental-key = ["ID"]
[[steps]]
name = "output"
type = "csv-output"
file = {:?}
"#,
            failed_output.to_string_lossy()
        );
        let failed_def = crate::definition::parse(&bad).unwrap();
        let failed_opts = crate::runner::RunOptions {
            state_file: Some(failed_state.clone()),
            ..Default::default()
        };
        assert!(crate::runner::run(&failed_def, &failed_opts).is_err());
        assert!(!failed_state.exists());
        assert_eq!(
            std::fs::read_to_string(failed_output).unwrap(),
            "old output"
        );
    }

    #[test]
    fn live_snowflake_output_commits_and_rolls_back() {
        use hoppin_core::data::{DataType, Field};
        use hoppin_snowflake::Executor;
        if std::env::var("HOPPIN_TEST_SNOWFLAKE").as_deref() != Ok("1") {
            return;
        }
        let config = hoppin_snowflake::SnowflakeConfig::from_env().unwrap();
        let table = format!("HOPPIN_OUTPUT_TEST_{:016X}", fastrand::u64(..));
        struct Cleanup {
            config: hoppin_snowflake::SnowflakeConfig,
            table: String,
        }
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let rt = runtime().unwrap();
                rt.block_on(async {
                    if let Ok(mut s) = hoppin_snowflake::connect(&self.config).await {
                        let _ = s
                            .execute(&format!("DROP TABLE IF EXISTS {}", self.table))
                            .await;
                    }
                });
            }
        }
        let _cleanup = Cleanup {
            config: config.clone(),
            table: table.clone(),
        };
        let rt = runtime().unwrap();
        let mut session = rt.block_on(hoppin_snowflake::connect(&config)).unwrap();
        rt.block_on(session.execute(&format!(
            "CREATE TABLE {table} (\"NAME\" VARCHAR, \"AMOUNT\" NUMBER(10,2))"
        )))
        .unwrap();
        let schema = Schema::new(vec![
            Field::new("NAME", DataType::String),
            Field::new("AMOUNT", DataType::String),
        ]);
        let row = |name: &str, amount: &str| Row {
            row: 1,
            values: vec![Value::Text(name.into()), Value::Text(amount.into())],
        };
        let mut writer = DbWriter::start("snowflake://", &table, Write::default(), "test");
        writer.begin(&schema).unwrap();
        writer.write(row("東京", "12.30")).unwrap();
        assert_eq!(writer.commit().unwrap(), 1);
        assert_eq!(
            rt.block_on(session.query_i64(&format!("SELECT COUNT(*) FROM {table}")))
                .unwrap(),
            1
        );
        let mut aborted = DbWriter::start(
            "snowflake://",
            &table,
            Write {
                truncate: true,
                ..Write::default()
            },
            "test",
        );
        aborted.begin(&schema).unwrap();
        aborted.write(row("大阪", "7.50")).unwrap();
        aborted.prepare().unwrap();
        aborted.abort();
        assert_eq!(
            rt.block_on(
                session.query_i64(&format!("SELECT COUNT(*) FROM {table} WHERE NAME = '東京'"))
            )
            .unwrap(),
            1
        );
        let mut invalid = DbWriter::start(
            "snowflake://",
            &table,
            Write {
                truncate: true,
                ..Write::default()
            },
            "test",
        );
        invalid.begin(&schema).unwrap();
        invalid.write(row("invalid", "not a number")).unwrap();
        assert!(invalid.commit().is_err());
        assert_eq!(
            rt.block_on(
                session.query_i64(&format!("SELECT COUNT(*) FROM {table} WHERE NAME = '東京'"))
            )
            .unwrap(),
            1
        );
        let pipeline = format!(
            r#"
format = 1
[[steps]]
name = "input"
type = "data-grid"
columns = ["NAME", "AMOUNT"]
rows = [["名古屋", "8.20"]]
[[steps]]
name = "output"
type = "db-output"
url = "snowflake://"
table = "{table}"
"#
        );
        let definition = crate::definition::parse(&pipeline).unwrap();
        crate::runner::run(&definition, &crate::runner::RunOptions::default()).unwrap();
        assert_eq!(
            rt.block_on(session.query_i64(&format!(
                "SELECT COUNT(*) FROM {table} WHERE NAME = '名古屋' AND AMOUNT = 8.20"
            )))
            .unwrap(),
            1
        );
        let mut replaced = DbWriter::start(
            "snowflake://",
            &table,
            Write {
                truncate: true,
                ..Write::default()
            },
            "test",
        );
        replaced.begin(&schema).unwrap();
        replaced.write(row("大阪", "7.50")).unwrap();
        assert_eq!(replaced.commit().unwrap(), 1);
        assert_eq!(
            rt.block_on(session.query_i64(&format!(
                "SELECT COUNT(*) FROM {table} WHERE NAME = '大阪' AND AMOUNT = 7.50"
            )))
            .unwrap(),
            1
        );
    }

    #[test]
    fn live_snowflake_pipeline_writes_csv() {
        if std::env::var("HOPPIN_TEST_SNOWFLAKE").as_deref() != Ok("1") {
            return;
        }
        let path =
            std::env::temp_dir().join(format!("hoppin-snowflake-query-{}.csv", std::process::id()));
        let input = format!(
            r#"
format = 1
[[steps]]
name = "source"
type = "db-input"
url = "snowflake://"
query = "SELECT '東京' AS CITY, 12.30::NUMBER(10,2) AS AMOUNT"
[[steps]]
name = "output"
type = "csv-output"
file = {:?}
"#,
            path.to_string_lossy()
        );
        let pipeline = crate::definition::parse(&input).unwrap();
        crate::runner::run(&pipeline, &crate::runner::RunOptions::default()).unwrap();
        let csv = std::fs::read_to_string(&path).unwrap();
        assert!(csv.contains("東京,12.30"), "{csv:?}");
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn live_snowflake_query_preserves_values_and_empty_results() {
        if std::env::var("HOPPIN_TEST_SNOWFLAKE").as_deref() != Ok("1") {
            return;
        }
        let query = "SELECT 123456789012345678901234567890::NUMBER(30,0) AS N, \
            12.30::NUMBER(10,2) AS D, '日本語'::VARCHAR AS T, \
            ''::VARCHAR AS EMPTY_TEXT, NULL::VARCHAR AS MISSING, \
            TRUE AS FLAG, TO_DATE('2026-12-19') AS DAY";
        let mut source = open_source("snowflake://", Some(query), None, None).unwrap();
        assert_eq!(
            source.schema().names().collect::<Vec<_>>(),
            ["N", "D", "T", "EMPTY_TEXT", "MISSING", "FLAG", "DAY"]
        );
        let Some(Item::Row(row)) = source.next_item().unwrap() else {
            panic!("missing row")
        };
        assert_eq!(
            row.values,
            vec![
                Value::Decimal("123456789012345678901234567890".into()),
                Value::Decimal("12.30".into()),
                Value::Text("日本語".into()),
                Value::Text("".into()),
                Value::Null,
                Value::Bool(true),
                Value::Text("2026-12-19".into()),
            ]
        );
        assert!(source.next_item().unwrap().is_none());
        let mut empty = open_source(
            "snowflake://",
            Some("SELECT 1 AS N WHERE FALSE"),
            None,
            None,
        )
        .unwrap();
        assert_eq!(empty.schema().names().collect::<Vec<_>>(), ["N"]);
        assert!(empty.next_item().unwrap().is_none());
    }
}
