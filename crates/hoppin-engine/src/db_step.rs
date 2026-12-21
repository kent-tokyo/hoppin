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
    plan_append, plan_append_direct, plan_merge, plan_merge_changed, run_plan,
};
use hoppin_db::{Db, redact_url};

#[cfg(test)]
#[path = "snowflake_incremental_tests.rs"]
mod snowflake_incremental_tests;

/// Batches in flight between the threads.
const QUEUE: usize = 4;
/// Rows sent together: one hand-over per row made each row wake the other
/// thread.
const BATCH: usize = 256;

pub(crate) const CREATE_RECOVERY_LEDGER: &str = "CREATE TABLE IF NOT EXISTS hoppin_recovery_commits (marker TEXT PRIMARY KEY, identity TEXT NOT NULL)";

/// Create the ledger before opening a write transaction. MySQL DDL commits
/// implicitly, so it must never run between output writes and their marker.
pub(crate) async fn recovery_ledger(db: &mut Db) -> Result<(), String> {
    let sql = match db.dialect() {
        Dialect::Sqlite | Dialect::Postgres => CREATE_RECOVERY_LEDGER,
        Dialect::MySql => {
            "CREATE TABLE IF NOT EXISTS hoppin_recovery_commits (marker VARCHAR(191) CHARACTER SET ascii COLLATE ascii_bin PRIMARY KEY, identity LONGTEXT NOT NULL) ENGINE=InnoDB"
        }
        _ => return Err("recoverable output requires SQLite, PostgreSQL or MySQL".into()),
    };
    db.execute(sql)
        .await
        .map_err(|e| format!("cannot create recovery ledger: {e}"))?;
    if db.dialect() == Dialect::MySql {
        require_innodb(db, "hoppin_recovery_commits").await?;
        let pk = db
            .primary_key("hoppin_recovery_commits")
            .await
            .map_err(|e| e.to_string())?;
        if pk != ["marker"] {
            return Err("recovery ledger must have marker as its primary key".into());
        }
        // A pre-existing table may have the right name and engine but a
        // lossy marker or identity column. Reject it before writing rows.
        let columns = db
            .query_text(
                "SELECT COLUMN_NAME FROM information_schema.COLUMNS \
             WHERE TABLE_SCHEMA = DATABASE() AND TABLE_NAME = 'hoppin_recovery_commits' \
             AND ((COLUMN_NAME = 'marker' AND DATA_TYPE = 'varchar' \
                   AND CHARACTER_MAXIMUM_LENGTH = 191 AND CHARACTER_SET_NAME = 'ascii' \
                   AND COLLATION_NAME = 'ascii_bin' AND IS_NULLABLE = 'NO') \
                  OR (COLUMN_NAME = 'identity' AND DATA_TYPE = 'longtext' \
                      AND IS_NULLABLE = 'NO')) ORDER BY COLUMN_NAME",
            )
            .await
            .map_err(|e| e.to_string())?;
        if columns
            != vec![
                vec![Some("identity".to_owned())],
                vec![Some("marker".to_owned())],
            ]
        {
            return Err("incompatible MySQL recovery ledger schema".into());
        }
    }
    Ok(())
}

async fn require_innodb(db: &mut Db, table: &str) -> Result<(), String> {
    let parts: Vec<_> = table.split('.').collect();
    let dialect = db.dialect();
    let (schema, name) = match parts.as_slice() {
        [name] if !name.is_empty() => ("DATABASE()".to_owned(), *name),
        [schema, name] if !schema.is_empty() && !name.is_empty() => {
            (dialect.quote_str(schema), *name)
        }
        _ => return Err("invalid MySQL table name".into()),
    };
    let sql = format!(
        "SELECT ENGINE FROM information_schema.TABLES WHERE TABLE_SCHEMA = {schema} AND TABLE_NAME = {} AND TABLE_TYPE = 'BASE TABLE'",
        dialect.quote_str(name)
    );
    let rows = db.query_text(&sql).await.map_err(|e| e.to_string())?;
    match rows.as_slice() {
        [row]
            if row
                .first()
                .and_then(|s| s.as_deref())
                .is_some_and(|s| s.eq_ignore_ascii_case("InnoDB")) =>
        {
            Ok(())
        }
        _ => Err(format!(
            "recoverable MySQL table `{table}` must exist and use InnoDB"
        )),
    }
}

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
    /// Check already-typed values when a recoverable upsert requires exact values.
    strict_values: bool,
    sqlite_lossless: bool,
    float32_columns: Vec<bool>,
    integer_bounds: Vec<Option<(i128, i128)>>,
    fixed_char_lengths: Vec<Option<u32>>,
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
                strict_values: false,
                sqlite_lossless: false,
                float32_columns: Vec::new(),
                integer_bounds: Vec::new(),
                fixed_char_lengths: Vec::new(),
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
                    if let (Some(Some(length)), Some(value)) =
                        (self.fixed_char_lengths.get(i), row.values.get(i))
                        && !fixed_char_compatible(value, *length)
                    {
                        let mut location = Location::file(&self.name).with_row(row.row);
                        location.column = Some(self.schema.fields[i].name.clone());
                        return Ok(Some(Item::Rejected(Rejected {
                            location,
                            reason: format!(
                                "value would be padded, trimmed, or truncated by fixed-length CHAR({length})"
                            ),
                            raw: row.values.iter().map(ToString::to_string).collect(),
                        })));
                    }
                    if self.strict_values
                        && let Some(value) = row.values.get(i)
                        && !strict_input_compatible(*ty, value)
                    {
                        let mut location = Location::file(&self.name).with_row(row.row);
                        location.column = Some(self.schema.fields[i].name.clone());
                        return Ok(Some(Item::Rejected(Rejected {
                            location,
                            reason: format!(
                                "incompatible typed value for {ty}; cast explicitly before loading"
                            ),
                            raw: row.values.iter().map(ToString::to_string).collect(),
                        })));
                    }
                    let raw = match row.values.get(i) {
                        Some(Value::Text(text)) => Some(text.clone()),
                        Some(value @ (Value::Int(_) | Value::Decimal(_) | Value::Float(_)))
                            if self.strict_values
                                && matches!(
                                    ty,
                                    ColumnType::Integer
                                        | ColumnType::Decimal { .. }
                                        | ColumnType::Float
                                ) =>
                        {
                            Some(value.to_string())
                        }
                        Some(value @ (Value::Date(_) | Value::Timestamp(_)))
                            if self.strict_values
                                && matches!(ty, ColumnType::Date | ColumnType::Timestamp) =>
                        {
                            Some(value.to_string())
                        }
                        _ => None,
                    };
                    if let Some(raw) = raw {
                        let converted = coerce(*ty, &raw).and_then(|value| {
                            if self.strict_values
                                && (matches!(ty, ColumnType::Float)
                                    || (self.sqlite_lossless && matches!(ty, ColumnType::Decimal { .. })))
                                && let Value::Decimal(number) = &value
                            {
                                hoppin_core::sql::check_binary_float(number)?;
                            }
                            if let Some(Some((min, max))) = self.integer_bounds.get(i) {
                                let number = value.to_string().parse::<i128>()
                                    .map_err(|_| "integer value is out of range".to_string())?;
                                if number < *min || number > *max {
                                    return Err("integer value is out of range for the destination column".into());
                                }
                            }
                            if self.float32_columns.get(i).copied().unwrap_or(false) {
                                let number = value.to_string().parse::<f64>()
                                    .ok().filter(|v| v.is_finite())
                                    .ok_or_else(|| "invalid floating-point value".to_string())?;
                                if (number as f32) as f64 != number {
                                    return Err("floating-point value would lose precision in a 32-bit column".into());
                                }
                            }
                            Ok(value)
                        });
                        match converted {
                            Ok(value) => row.values[i] = value,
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

/// Atomic upserts may convert text and compatible numeric/temporal values,
/// but must not rely on database-specific implicit cross-family casts.
fn strict_input_compatible(ty: ColumnType, value: &Value) -> bool {
    match ty {
        ColumnType::Integer | ColumnType::Decimal { .. } | ColumnType::Float => matches!(
            value,
            Value::Null | Value::Text(_) | Value::Int(_) | Value::Decimal(_) | Value::Float(_)
        ),
        ColumnType::Date | ColumnType::Timestamp => matches!(
            value,
            Value::Null | Value::Text(_) | Value::Date(_) | Value::Timestamp(_)
        ),
        ColumnType::Other => true,
    }
}

/// Fixed-width CHAR may pad short values or trim trailing spaces on read.
/// Restrict atomic writes to strings that survive either behavior unchanged.
fn fixed_char_compatible(value: &Value, length: u32) -> bool {
    match value {
        Value::Null => true,
        Value::Text(text) => text.chars().count() == length as usize && !text.ends_with(' '),
        _ => false,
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

pub(crate) fn load_id() -> String {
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
    pub min_rows: u64,
    pub work_table: Option<String>,
    pub mode: Option<MergeMode>,
    pub keys: Vec<String>,
    pub update: Vec<String>,
    pub skip_unchanged: bool,
    pub stage: Option<String>,
    pub stage_url: Option<String>,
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
        Self::start_with_marker(url, table, how, source_name, None)
    }

    pub fn start_with_marker(
        url: &str,
        table: &str,
        how: Write,
        source_name: &str,
        marker: Option<String>,
    ) -> DbWriter {
        Self::start_with_identity(
            url,
            table,
            how,
            source_name,
            marker.map(|m| (m, String::new())),
        )
    }

    pub fn start_with_identity(
        url: &str,
        table: &str,
        how: Write,
        source_name: &str,
        marker: Option<(String, String)>,
    ) -> DbWriter {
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
            rt.block_on(load(url_, table, how, source_name, rx, gate, marker))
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
    marker: Option<(String, String)>,
) -> Result<u64, String> {
    if url == "snowflake://" {
        if marker.is_some() {
            return Err("recoverable output is not supported for Snowflake".into());
        }
        return load_snowflake(table, how, source_name, rx, gate).await;
    }
    if how.work_table.is_some() {
        return Err("`work-table` is only supported for snowflake:// outputs".into());
    }
    if how.stage.is_some() || how.stage_url.is_some() {
        return Err("`stage` and `stage-url` are only supported for snowflake:// outputs".into());
    }
    let mut db = connect(&url).await?;
    if marker.is_some() {
        recovery_ledger(&mut db).await?;
        if db.dialect() == Dialect::MySql {
            require_innodb(&mut db, &table).await?;
        }
    }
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
    source.strict_values = how.skip_unchanged;
    source.sqlite_lossless = how.skip_unchanged && d == Dialect::Sqlite;
    if how.skip_unchanged {
        let defs = db
            .column_defs(&table)
            .await
            .map_err(|e| format!("cannot read output column definitions: {e}"))?;
        source.fixed_char_lengths = columns
            .iter()
            .map(|column| {
                let def = defs
                    .iter()
                    .find(|def| {
                        def.name == *column
                            || (d != Dialect::Postgres && def.name.eq_ignore_ascii_case(column))
                    })
                    .ok_or_else(|| format!("cannot determine output type for `{column}`"))?;
                let declared = def.declared.trim().to_ascii_lowercase();
                let base = declared.split([' ', '(']).next().unwrap_or("");
                if (d == Dialect::Postgres
                    && matches!(declared.as_str(), "character" | "char" | "bpchar"))
                    || (d == Dialect::MySql && base == "char")
                {
                    return def.length.map(Some).ok_or_else(|| {
                        format!("cannot determine fixed character length for `{column}`")
                    });
                }
                Ok(None)
            })
            .collect::<Result<Vec<_>, String>>()?;
        source.integer_bounds = columns
            .iter()
            .zip(&source.types)
            .map(|(column, ty)| {
                if *ty != ColumnType::Integer {
                    return Ok(None);
                }
                let def = defs
                    .iter()
                    .find(|def| {
                        def.name == *column
                            || (d != Dialect::Postgres && def.name.eq_ignore_ascii_case(column))
                    })
                    .ok_or_else(|| format!("cannot determine integer type for `{column}`"))?;
                integer_bounds(d, &def.declared)
                    .map(Some)
                    .ok_or_else(|| format!("unsupported integer output type for `{column}`"))
            })
            .collect::<Result<Vec<_>, String>>()?;
        source.float32_columns = columns
            .iter()
            .zip(&source.types)
            .map(|(column, ty)| {
                if *ty != ColumnType::Float {
                    return Ok(false);
                }
                if d == Dialect::Sqlite {
                    return Ok(false);
                }
                let def = defs
                    .iter()
                    .find(|def| {
                        def.name == *column
                            || (d != Dialect::Postgres && def.name.eq_ignore_ascii_case(column))
                    })
                    .ok_or_else(|| {
                        format!("cannot determine floating-point type for `{column}`")
                    })?;
                let declared = def.declared.trim().to_ascii_lowercase();
                let base = declared.split([' ', '(']).next().unwrap_or("");
                match (d, base) {
                    (Dialect::Postgres, "real" | "float4") | (Dialect::MySql, "float") => Ok(true),
                    (Dialect::Postgres, "double" | "float8") | (Dialect::MySql, "double") => {
                        Ok(false)
                    }
                    _ => Err(format!(
                        "unsupported floating-point output type for `{column}`"
                    )),
                }
            })
            .collect::<Result<Vec<_>, String>>()?;
    }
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
        if how.skip_unchanged {
            let numeric_columns = target
                .columns
                .iter()
                .filter(|column| {
                    types.iter().any(|(name, ty)| {
                        (name == *column
                            || (d != Dialect::Postgres && name.eq_ignore_ascii_case(column)))
                            && matches!(
                                ty,
                                ColumnType::Integer
                                    | ColumnType::Decimal { .. }
                                    | ColumnType::Float
                            )
                    })
                })
                .cloned()
                .collect::<Vec<_>>();
            plan_merge_changed(
                d,
                &target,
                &meta,
                mode,
                &keys,
                &how.update,
                &numeric_columns,
            )?
        } else {
            plan_merge(d, &target, &meta, mode, &keys, &how.update).map_err(|e| e.to_string())?
        }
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
    if let Some((marker, identity)) = marker {
        let begin = head
            .steps
            .iter()
            .position(|step| matches!(step, Step::Begin(_)))
            .ok_or("recoverable output requires a transaction")?;
        head.steps.insert(
            begin + 1,
            Step::Sql(format!(
                "INSERT INTO hoppin_recovery_commits (marker, identity) VALUES ({}, {})",
                d.quote_str(&marker),
                d.quote_str(&identity)
            )),
        );
    }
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

/// Bounds of a database integer column. SQLite stores INTEGER-affinity values
/// in signed 64-bit slots even when the declaration says SMALLINT.
fn integer_bounds(dialect: Dialect, declared: &str) -> Option<(i128, i128)> {
    if dialect == Dialect::Sqlite {
        return Some((i64::MIN as i128, i64::MAX as i128));
    }
    let text = declared.trim().to_ascii_lowercase();
    let base = text.split([' ', '(']).next()?;
    let bits = match (dialect, base) {
        (Dialect::Postgres, "smallint" | "int2") | (Dialect::MySql, "smallint") => 16,
        (Dialect::Postgres, "integer" | "int" | "int4") | (Dialect::MySql, "int" | "integer") => 32,
        (Dialect::Postgres, "bigint" | "int8") | (Dialect::MySql, "bigint") => 64,
        (Dialect::MySql, "tinyint") => 8,
        (Dialect::MySql, "mediumint") => 24,
        _ => return None,
    };
    let unsigned = dialect == Dialect::MySql
        && text
            .split_whitespace()
            .any(|part| part == "unsigned" || part == "zerofill");
    if unsigned {
        Some((0, (1_i128 << bits) - 1))
    } else {
        Some((-(1_i128 << (bits - 1)), (1_i128 << (bits - 1)) - 1))
    }
}

/// Read column types together with their names, preserving quoted names.
/// Fail closed when metadata is unavailable: an unknown binary or JSON type
/// must not be silently coerced according to session-specific settings.
async fn snowflake_output_types<E: hoppin_snowflake::Executor>(
    session: &mut E,
    table: &str,
    columns: &[String],
) -> Result<Vec<String>, String> {
    let sql = hoppin_snowflake::columns_query(table).replacen(
        "SELECT COLUMN_NAME FROM",
        "SELECT TO_JSON(ARRAY_CONSTRUCT(COLUMN_NAME, DATA_TYPE)) FROM",
        1,
    );
    let rows = session
        .query_strings(&sql)
        .await
        .map_err(|e| format!("cannot read column types for {table}: {e}"))?
        .ok_or_else(|| format!("cannot read column types for {table}"))?;
    if rows.is_empty() {
        return Err(format!(
            "table {table} not found (or no access to it). Names are case-sensitive: a table created without quotes has an upper-case name"
        ));
    }
    let mut names = Vec::with_capacity(rows.len());
    let mut types = Vec::with_capacity(rows.len());
    for row in rows {
        let pair: [String; 2] = serde_json::from_str(&row)
            .map_err(|e| format!("cannot decode column metadata for {table}: {e}"))?;
        names.push(pair[0].clone());
        types.push(pair[1].clone());
    }
    check_columns(table, columns, &names, true)?;
    Ok(columns
        .iter()
        .map(|c| {
            let pos = names
                .iter()
                .position(|n| n == c)
                .expect("columns were checked");
            types[pos].clone()
        })
        .collect())
}

/// Snowflake cannot implicitly insert VARCHAR into semi-structured columns.
/// Parse those values in a SELECT over the bound VALUES; use explicit HEX for
/// BINARY so session-level BINARY_INPUT_FORMAT cannot change their meaning.
fn snowflake_insert_sql(
    stage: &str,
    names: &str,
    placeholders: &str,
    batch_rows: usize,
    types: Option<&[String]>,
) -> String {
    let values = vec![placeholders; batch_rows].join(", ");
    let Some(types) = types.filter(|types| {
        types
            .iter()
            .any(|t| matches!(t.as_str(), "VARIANT" | "OBJECT" | "ARRAY" | "BINARY"))
    }) else {
        return format!("INSERT INTO {stage} ({names}) VALUES {values}");
    };
    let expressions = types
        .iter()
        .enumerate()
        .map(|(i, ty)| {
            let column = format!("column{}", i + 1);
            match ty.as_str() {
                "VARIANT" => format!("PARSE_JSON({column})"),
                "OBJECT" => format!("PARSE_JSON({column})::OBJECT"),
                "ARRAY" => format!("PARSE_JSON({column})::ARRAY"),
                "BINARY" => format!("TO_BINARY({column}, 'HEX')"),
                _ => column,
            }
        })
        .collect::<Vec<_>>()
        .join(", ");
    format!("INSERT INTO {stage} ({names}) SELECT {expressions} FROM VALUES {values}")
}

/// Snowflake's casts from VARIANT to OBJECT/ARRAY return NULL for a
/// mismatched type, so check before sending instead of losing data silently.
fn validate_snowflake_complex_row(
    row: &Row,
    columns: &[String],
    types: &[String],
) -> Result<(), String> {
    for (i, ty) in types.iter().enumerate() {
        if !matches!(ty.as_str(), "VARIANT" | "OBJECT" | "ARRAY") {
            continue;
        }
        if let Value::Null = &row.values[i] {
            continue;
        }
        let text = row.values[i].to_string();
        hoppin_snowflake::exec::validate_json_value(ty, &text)
            .map_err(|e| format!("row {}, column {}: {e}", row.row, columns[i]))?;
    }
    Ok(())
}

/// Adapts pipeline rows to the staged loader.
struct SnowflakeRows<'a> {
    source: &'a mut RecvSource,
    columns: Vec<String>,
}

impl hoppin_snowflake::RowSource for SnowflakeRows<'_> {
    fn columns(&self) -> &[String] {
        &self.columns
    }
    fn next_row(&mut self) -> Result<Option<Vec<Option<String>>>, String> {
        match self.source.next_item().map_err(|e| e.to_string())? {
            Some(Item::Row(row)) => {
                if row.values.len() != self.columns.len() {
                    return Err(format!(
                        "row {} has {} values, expected {}",
                        row.row,
                        row.values.len(),
                        self.columns.len()
                    ));
                }
                Ok(Some(
                    row.values
                        .into_iter()
                        .map(|v| match v {
                            Value::Null => None,
                            other => Some(other.to_string()),
                        })
                        .collect(),
                ))
            }
            Some(Item::Rejected(row)) => Err(row.reason),
            None => Ok(None),
        }
    }
}

/// Load into a session-local staging table before preparing the transaction.
pub(crate) fn minimum_rows_error(output: &str, count: u64, minimum: u64) -> String {
    format!("{output}: replacement needs at least {minimum} rows but received {count}")
}

async fn load_snowflake(
    table: String,
    how: Write,
    source_name: String,
    rx: Receiver<Msg>,
    gate: Gate,
) -> Result<u64, String> {
    use hoppin_snowflake::Executor;
    use hoppin_snowflake::replace::{quote_ident, quote_name};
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
    let staged = match (&how.stage, &how.stage_url) {
        (Some(stage), Some(url)) => Some(crate::snowflake_stage::StageLocation::parse(stage, url)?),
        (None, None) => None,
        _ => return Err("`stage` and `stage-url` must be specified together".into()),
    };
    let config = hoppin_snowflake::SnowflakeConfig::from_env().map_err(|e| e.to_string())?;
    let mut session = hoppin_snowflake::connect(&config)
        .await
        .map_err(|e| e.to_string())?;
    let target_types = snowflake_output_types(&mut session, &table, &columns).await?;
    let check_json = target_types
        .iter()
        .any(|t| matches!(t.as_str(), "VARIANT" | "OBJECT" | "ARRAY"));
    if let Some(stage) = &staged {
        stage.check(&mut session).await?;
    }
    let target = quote_name(&table);
    let keys = if how.mode.is_some() && how.keys.is_empty() {
        let sql = format!(
            "SHOW PRIMARY KEYS IN TABLE {target} ->> SELECT \"column_name\" FROM $1 ORDER BY \"key_sequence\""
        );
        let pk = session
            .query_strings(&sql)
            .await
            .map_err(|e| format!("cannot read the primary key of {table}: {e}"))?
            .unwrap_or_default();
        if pk.is_empty() {
            return Err(format!("table {table} has no primary key; specify `keys`"));
        }
        pk
    } else {
        how.keys.clone()
    };
    if how.mode.is_some() {
        for name in keys.iter().chain(&how.update) {
            if !columns.contains(name) {
                return Err(format!("key or update column {name:?} is not in the input"));
            }
        }
    }
    let stage_name = format!("HOPPIN_STAGE_{:016X}", fastrand::u64(..));
    if table.rsplit('.').next() == Some(stage_name.as_str()) {
        return Err("staging table matches output table".into());
    }
    let stage = if let Some(work_table) = &how.work_table {
        hoppin_snowflake::replace::check_work_table(&table, work_table)?;
        let work_types = snowflake_output_types(&mut session, work_table, &columns).await?;
        if work_types != target_types {
            return Err("work-table column types must match the target".into());
        }
        quote_name(work_table)
    } else {
        let stage = quote_ident(&stage_name);
        session
            .execute(&format!("CREATE TEMPORARY TABLE {stage} LIKE {target}"))
            .await
            .map_err(|e| e.to_string())?;
        stage
    };
    let result = async {
        if how.work_table.is_some() {
            session
                .execute("BEGIN TRANSACTION")
                .await
                .map_err(|e| e.to_string())?;
            if session
                .query_i64(&format!("SELECT COUNT(*) FROM {stage}"))
                .await
                .map_err(|e| e.to_string())?
                != 0
            {
                return Err("work-table must be empty before the load".into());
            }
        }
        let names = columns
            .iter()
            .map(|c| quote_ident(c))
            .collect::<Vec<_>>()
            .join(", ");
        let count = if let Some(target) = staged {
            let mut files = crate::snowflake_stage::S3Stage::new(&target.location, &target.url);
            let mut rows = SnowflakeRows {
                source: &mut source,
                columns: columns.clone(),
            };
            hoppin_snowflake::exec::load_rows_staged(
                &mut session,
                &stage,
                &mut rows,
                &target_types,
                &mut files,
            )
            .await
            .map_err(|e| e.to_string())?
        } else {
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
                        if check_json {
                            validate_snowflake_complex_row(&row, &columns, &target_types)?;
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
                    let sql = snowflake_insert_sql(
                        &stage,
                        &names,
                        &placeholders,
                        batch_rows,
                        Some(&target_types),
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
            count
        };
        if count < how.min_rows {
            return Err(minimum_rows_error(&table, count, how.min_rows));
        }
        let merge = match how.mode {
            Some(mode) => Some(snowflake_merge_sql(
                &target,
                &stage,
                &columns,
                &keys,
                &how.update,
                mode,
            )?),
            None => None,
        };
        if how.work_table.is_none() {
            session
                .execute("BEGIN TRANSACTION")
                .await
                .map_err(|e| e.to_string())?;
        }
        if how.truncate {
            session
                .execute(&format!("DELETE FROM {target}"))
                .await
                .map_err(|e| e.to_string())?;
        }
        if let Some((duplicate_check, target_duplicate_check, missing_check, statement)) = &merge {
            if session
                .query_i64(duplicate_check)
                .await
                .map_err(|e| e.to_string())?
                > 0
            {
                return Err("the source has duplicate keys; no rows were changed".into());
            }
            if session
                .query_i64(target_duplicate_check)
                .await
                .map_err(|e| e.to_string())?
                > 0
            {
                return Err("the target has duplicate matching keys; no rows were changed".into());
            }
            if let Some(sql) = missing_check
                && session.query_i64(sql).await.map_err(|e| e.to_string())? > 0
            {
                return Err("source rows have no matching key; use upsert to add them".into());
            }
            if let Some(sql) = statement {
                session.execute(sql).await.map_err(|e| e.to_string())?;
            }
        } else {
            session
                .execute(&format!(
                    "INSERT INTO {target} ({names}) SELECT {names} FROM {stage}"
                ))
                .await
                .map_err(|e| e.to_string())?;
        }
        if how.work_table.is_some() {
            session
                .execute(&format!("DELETE FROM {stage}"))
                .await
                .map_err(|e| e.to_string())?;
        }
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

/// Validate and build the duplicate check, missing-key check and MERGE.
fn snowflake_merge_sql(
    target: &str,
    stage: &str,
    columns: &[String],
    keys: &[String],
    update: &[String],
    mode: MergeMode,
) -> Result<(String, String, Option<String>, Option<String>), String> {
    use hoppin_snowflake::replace::quote_ident;
    if keys.is_empty() {
        return Err("key-based output needs at least one key".into());
    }
    for column in keys.iter().chain(update) {
        if !columns.contains(column) {
            return Err(format!(
                "key or update column {column:?} is not in the input"
            ));
        }
    }
    let key_names = keys
        .iter()
        .map(|k| quote_ident(k))
        .collect::<Vec<_>>()
        .join(", ");
    let on = keys
        .iter()
        .map(|k| format!("t.{0} = s.{0}", quote_ident(k)))
        .collect::<Vec<_>>()
        .join(" AND ");
    let duplicate = format!(
        "SELECT COUNT(*) FROM (SELECT {key_names} FROM {stage} GROUP BY {key_names} HAVING COUNT(*) > 1)"
    );
    let target_keys = keys
        .iter()
        .map(|k| format!("t.{}", quote_ident(k)))
        .collect::<Vec<_>>()
        .join(", ");
    let target_duplicate = format!(
        "SELECT COUNT(*) FROM (SELECT {target_keys} FROM {target} t WHERE EXISTS (SELECT 1 FROM {stage} s WHERE {on}) GROUP BY {target_keys} HAVING COUNT(*) > 1)"
    );
    let missing = (mode == MergeMode::Update).then(|| {
        format!(
            "SELECT COUNT(*) FROM {stage} s WHERE NOT EXISTS (SELECT 1 FROM {target} t WHERE {on})"
        )
    });
    let updates: Vec<&String> = if update.is_empty() {
        columns.iter().filter(|c| !keys.contains(c)).collect()
    } else {
        update.iter().collect()
    };
    let mut clauses = Vec::new();
    if matches!(mode, MergeMode::Upsert | MergeMode::Update) && !updates.is_empty() {
        let set = updates
            .iter()
            .map(|c| format!("{0} = s.{0}", quote_ident(c)))
            .collect::<Vec<_>>()
            .join(", ");
        clauses.push(format!("WHEN MATCHED THEN UPDATE SET {set}"));
    }
    if mode == MergeMode::Delete {
        clauses.push("WHEN MATCHED THEN DELETE".to_string());
    }
    if matches!(mode, MergeMode::Upsert | MergeMode::InsertNew) {
        let names = columns
            .iter()
            .map(|c| quote_ident(c))
            .collect::<Vec<_>>()
            .join(", ");
        let values = columns
            .iter()
            .map(|c| format!("s.{}", quote_ident(c)))
            .collect::<Vec<_>>()
            .join(", ");
        clauses.push(format!(
            "WHEN NOT MATCHED THEN INSERT ({names}) VALUES ({values})"
        ));
    }
    let statement = (!clauses.is_empty()).then(|| {
        format!(
            "MERGE INTO {target} t USING {stage} s ON {on} {}",
            clauses.join(" ")
        )
    });
    Ok((duplicate, target_duplicate, missing, statement))
}

#[cfg(test)]
mod snowflake_input_tests {
    use super::*;

    #[test]
    fn recovery_survives_process_killed_before_commit() {
        use hoppin_core::data::{DataType, Field};
        if let Ok(base) = std::env::var("HOPPIN_CRASH_TEST_DIR") {
            let dir = std::path::PathBuf::from(base);
            let url = std::env::var("HOPPIN_CRASH_TEST_URL").unwrap_or_else(|_| {
                format!("sqlite://{}?mode=rwc", dir.join("db.sqlite").display())
            });
            let table =
                std::env::var("HOPPIN_CRASH_TEST_TABLE").unwrap_or_else(|_| "output".into());
            let marker =
                std::env::var("HOPPIN_CRASH_TEST_MARKER").unwrap_or_else(|_| "crash-test".into());
            let mut writer =
                DbWriter::start_with_marker(&url, &table, Write::default(), "test", Some(marker));
            writer
                .begin(&Schema::new(vec![Field::new("id", DataType::Integer)]))
                .unwrap();
            writer
                .write(Row {
                    row: 1,
                    values: vec![Value::Int(42)],
                })
                .unwrap();
            writer.prepare().unwrap();
            if std::env::var_os("HOPPIN_CRASH_TEST_AFTER_COMMIT").is_some() {
                writer.commit().unwrap();
            }
            std::fs::write(dir.join("prepared"), b"ready").unwrap();
            loop {
                std::thread::park();
            }
        }
        let dir = std::env::temp_dir().join(format!(
            "hoppin-crash-{}-{}",
            std::process::id(),
            fastrand::u64(..)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let url = format!("sqlite://{}?mode=rwc", dir.join("db.sqlite").display());
        let rt = runtime().unwrap();
        rt.block_on(async {
            connect(&url)
                .await
                .unwrap()
                .execute("CREATE TABLE output (id INTEGER)")
                .await
                .unwrap();
        });
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "db_step::snowflake_input_tests::recovery_survives_process_killed_before_commit",
            ])
            .env("HOPPIN_CRASH_TEST_DIR", &dir)
            .spawn()
            .unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while !dir.join("prepared").exists() {
            assert!(
                child.try_wait().unwrap().is_none(),
                "worker exited before preparing"
            );
            assert!(
                std::time::Instant::now() < deadline,
                "worker did not prepare"
            );
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        child.kill().unwrap();
        child.wait().unwrap();
        let counts = rt.block_on(async {
            let mut db = connect(&url).await.unwrap();
            let rows = db.query_text("SELECT COUNT(*) FROM output").await.unwrap();
            let markers = db
                .query_text("SELECT COUNT(*) FROM hoppin_recovery_commits")
                .await
                .unwrap();
            (rows, markers)
        });
        assert_eq!(counts.0[0][0].as_deref(), Some("0"));
        assert_eq!(counts.1[0][0].as_deref(), Some("0"));
        let mut writer = DbWriter::start_with_marker(
            &url,
            "output",
            Write::default(),
            "test",
            Some("crash-test".into()),
        );
        writer
            .begin(&Schema::new(vec![Field::new("id", DataType::Integer)]))
            .unwrap();
        writer
            .write(Row {
                row: 1,
                values: vec![Value::Int(42)],
            })
            .unwrap();
        assert_eq!(writer.commit().unwrap(), 1);
        let rows = rt.block_on(async {
            connect(&url)
                .await
                .unwrap()
                .query_text("SELECT id FROM output")
                .await
                .unwrap()
        });
        assert_eq!(rows, vec![vec![Some("42".into())]]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn postgres_recovery_survives_process_kill() {
        use hoppin_core::data::{DataType, Field};
        let Ok(url) = std::env::var("HOPPIN_TEST_POSTGRES_URL") else {
            return;
        };
        let suffix = fastrand::u64(..);
        let table = format!("hoppin_crash_{suffix}");
        let dir = std::env::temp_dir().join(format!("hoppin-pg-crash-{suffix}"));
        std::fs::create_dir_all(&dir).unwrap();
        let rt = runtime().unwrap();
        rt.block_on(async {
            connect(&url)
                .await
                .unwrap()
                .execute(&format!("CREATE TABLE {table} (id INTEGER)"))
                .await
                .unwrap();
        });
        for after_commit in [false, true] {
            let marker = format!("crash-{suffix}-{after_commit}");
            let mut cmd = std::process::Command::new(std::env::current_exe().unwrap());
            cmd.args([
                "--exact",
                "db_step::snowflake_input_tests::recovery_survives_process_killed_before_commit",
            ])
            .env("HOPPIN_CRASH_TEST_DIR", &dir)
            .env("HOPPIN_CRASH_TEST_URL", &url)
            .env("HOPPIN_CRASH_TEST_TABLE", &table)
            .env("HOPPIN_CRASH_TEST_MARKER", &marker);
            if after_commit {
                cmd.env("HOPPIN_CRASH_TEST_AFTER_COMMIT", "1");
            }
            let mut child = cmd.spawn().unwrap();
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
            while !dir.join("prepared").exists() {
                assert!(child.try_wait().unwrap().is_none(), "worker exited early");
                assert!(std::time::Instant::now() < deadline, "worker timed out");
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            child.kill().unwrap();
            child.wait().unwrap();
            std::fs::remove_file(dir.join("prepared")).unwrap();
            let mut writer = DbWriter::start_with_marker(
                &url,
                &table,
                Write::default(),
                "test",
                Some(marker.clone()),
            );
            writer
                .begin(&Schema::new(vec![Field::new("id", DataType::Integer)]))
                .unwrap();
            writer
                .write(Row {
                    row: 1,
                    values: vec![Value::Int(42)],
                })
                .unwrap();
            assert_eq!(writer.commit().is_ok(), !after_commit);
            let rows = rt.block_on(async {
                connect(&url)
                    .await
                    .unwrap()
                    .query_text(&format!("SELECT id FROM {table}"))
                    .await
                    .unwrap()
            });
            assert_eq!(rows, vec![vec![Some("42".into())]]);
            rt.block_on(async {
                let mut db = connect(&url).await.unwrap();
                db.execute(&format!("DELETE FROM {table}")).await.unwrap();
                db.execute(&format!(
                    "DELETE FROM hoppin_recovery_commits WHERE marker = '{}'",
                    marker
                ))
                .await
                .unwrap();
            });
        }
        rt.block_on(async {
            connect(&url)
                .await
                .unwrap()
                .execute(&format!("DROP TABLE {table}"))
                .await
                .unwrap();
        });
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn recovery_survives_process_killed_after_commit() {
        use hoppin_core::data::{DataType, Field};
        let dir = std::env::temp_dir().join(format!(
            "hoppin-after-{}-{}",
            std::process::id(),
            fastrand::u64(..)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let url = format!("sqlite://{}?mode=rwc", dir.join("db.sqlite").display());
        let rt = runtime().unwrap();
        rt.block_on(async {
            connect(&url)
                .await
                .unwrap()
                .execute("CREATE TABLE output (id INTEGER)")
                .await
                .unwrap();
        });
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "db_step::snowflake_input_tests::recovery_survives_process_killed_before_commit",
            ])
            .env("HOPPIN_CRASH_TEST_DIR", &dir)
            .env("HOPPIN_CRASH_TEST_AFTER_COMMIT", "1")
            .spawn()
            .unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while !dir.join("prepared").exists() {
            assert!(
                child.try_wait().unwrap().is_none(),
                "worker exited before committing"
            );
            assert!(
                std::time::Instant::now() < deadline,
                "worker did not commit"
            );
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        child.kill().unwrap();
        child.wait().unwrap();
        let mut writer = DbWriter::start_with_marker(
            &url,
            "output",
            Write::default(),
            "test",
            Some("crash-test".into()),
        );
        writer
            .begin(&Schema::new(vec![Field::new("id", DataType::Integer)]))
            .unwrap();
        writer
            .write(Row {
                row: 1,
                values: vec![Value::Int(42)],
            })
            .unwrap();
        assert!(writer.commit().is_err());
        let rows = rt.block_on(async {
            connect(&url)
                .await
                .unwrap()
                .query_text("SELECT id FROM output")
                .await
                .unwrap()
        });
        assert_eq!(rows, vec![vec![Some("42".into())]]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn recovery_marker_commits_with_postgres_output() {
        use hoppin_core::data::{DataType, Field};
        let Ok(url) = std::env::var("HOPPIN_TEST_POSTGRES_URL") else {
            return;
        };
        let suffix = fastrand::u64(..);
        let table = format!("hoppin_marker_test_{suffix}");
        let marker = format!("test-{suffix}");
        let rt = runtime().unwrap();
        rt.block_on(async {
            connect(&url)
                .await
                .unwrap()
                .execute(&format!("CREATE TABLE {table} (id INTEGER)"))
                .await
                .unwrap();
        });
        let schema = Schema::new(vec![Field::new("id", DataType::Integer)]);
        let row = Row {
            row: 1,
            values: vec![Value::Int(42)],
        };
        let writer = || {
            DbWriter::start_with_marker(
                &url,
                &table,
                Write::default(),
                "test",
                Some(marker.clone()),
            )
        };
        let mut interrupted = writer();
        interrupted.begin(&schema).unwrap();
        interrupted.write(row.clone()).unwrap();
        interrupted.prepare().unwrap();
        interrupted.abort();
        let after_abort = rt.block_on(async {
            connect(&url)
                .await
                .unwrap()
                .query_text(&format!("SELECT COUNT(*) FROM {table}"))
                .await
                .unwrap()
        });
        assert_eq!(after_abort[0][0].as_deref(), Some("0"));
        let mut first = writer();
        first.begin(&schema).unwrap();
        first.write(row.clone()).unwrap();
        first.commit().unwrap();
        let mut replay = writer();
        replay.begin(&schema).unwrap();
        replay.write(row).unwrap();
        assert!(replay.commit().is_err());
        let rows = rt.block_on(async {
            connect(&url)
                .await
                .unwrap()
                .query_text(&format!("SELECT id FROM {table}"))
                .await
                .unwrap()
        });
        assert_eq!(rows, vec![vec![Some("42".into())]]);
        rt.block_on(async {
            let mut db = connect(&url).await.unwrap();
            db.execute(&format!(
                "DELETE FROM hoppin_recovery_commits WHERE marker = '{}'",
                marker
            ))
            .await
            .unwrap();
            db.execute(&format!("DROP TABLE {table}")).await.unwrap();
        });
    }

    #[test]
    fn recovery_marker_commits_with_sqlite_output() {
        use hoppin_core::data::{DataType, Field};
        let path = std::env::temp_dir().join(format!(
            "hoppin-marker-{}-{}.db",
            std::process::id(),
            fastrand::u64(..)
        ));
        let url = format!("sqlite://{}?mode=rwc", path.display());
        let rt = runtime().unwrap();
        rt.block_on(async {
            connect(&url)
                .await
                .unwrap()
                .execute("CREATE TABLE output (id INTEGER)")
                .await
                .unwrap();
        });
        let schema = Schema::new(vec![Field::new("id", DataType::Integer)]);
        let row = Row {
            row: 1,
            values: vec![Value::Int(42)],
        };
        let writer = || {
            DbWriter::start_with_marker(
                &url,
                "output",
                Write::default(),
                "test",
                Some("run-output".into()),
            )
        };
        let mut interrupted = writer();
        interrupted.begin(&schema).unwrap();
        interrupted.write(row.clone()).unwrap();
        interrupted.prepare().unwrap();
        interrupted.abort();
        let after_abort = rt.block_on(async {
            connect(&url)
                .await
                .unwrap()
                .query_text("SELECT COUNT(*) FROM output")
                .await
                .unwrap()
        });
        assert_eq!(after_abort[0][0].as_deref(), Some("0"));
        let mut first = writer();
        first.begin(&schema).unwrap();
        first.write(row.clone()).unwrap();
        first.commit().unwrap();
        let mut replay = writer();
        replay.begin(&schema).unwrap();
        replay.write(row).unwrap();
        assert!(replay.commit().is_err());
        let rows = rt.block_on(async {
            connect(&url)
                .await
                .unwrap()
                .query_text("SELECT id FROM output")
                .await
                .unwrap()
        });
        assert_eq!(rows, vec![vec![Some("42".into())]]);
        drop(rt);
        // SQLx closes dropped SQLite connections on background threads.
        // Windows may still deny removal while those handles are closing.
        #[cfg(windows)]
        for _ in 0..40 {
            match std::fs::remove_file(&path) {
                Ok(()) => return,
                Err(e) if e.raw_os_error() == Some(32) => {
                    std::thread::sleep(std::time::Duration::from_millis(25));
                }
                Err(e) => panic!("could not remove test database: {e}"),
            }
        }
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn snowflake_merge_quotes_identifiers_and_checks_modes() {
        let columns = vec!["ID".to_string(), "会社\"名".to_string()];
        let keys = vec!["ID".to_string()];
        let (duplicate, target_duplicate, missing, sql) =
            snowflake_merge_sql("target", "stage", &columns, &keys, &[], MergeMode::Upsert)
                .unwrap();
        assert!(duplicate.contains("GROUP BY \"ID\" HAVING COUNT(*) > 1"));
        assert!(
            target_duplicate
                .contains("WHERE EXISTS (SELECT 1 FROM stage s WHERE t.\"ID\" = s.\"ID\")")
        );
        assert!(target_duplicate.contains("GROUP BY t.\"ID\" HAVING COUNT(*) > 1"));
        assert!(missing.is_none());
        let sql = sql.unwrap();
        assert!(sql.contains("\"会社\"\"名\" = s.\"会社\"\"名\""));
        assert!(sql.contains("WHEN NOT MATCHED THEN INSERT"));
        let (_, _, missing, _) =
            snowflake_merge_sql("target", "stage", &columns, &keys, &[], MergeMode::Update)
                .unwrap();
        assert!(missing.unwrap().contains("NOT EXISTS"));
        assert!(
            snowflake_merge_sql("target", "stage", &columns, &[], &[], MergeMode::Upsert).is_err()
        );
        assert!(
            snowflake_merge_sql(
                "target",
                "stage",
                &columns,
                &["missing".into()],
                &[],
                MergeMode::Upsert
            )
            .is_err()
        );
    }

    #[test]
    fn live_snowflake_staged_pipeline_output() {
        use hoppin_core::data::{DataType, Field};
        use hoppin_snowflake::Executor;
        if std::env::var("HOPPIN_TEST_SNOWFLAKE_STAGE").is_err() {
            return;
        }
        let stage = std::env::var("HOPPIN_TEST_SNOWFLAKE_STAGE").unwrap();
        let stage_url = std::env::var("HOPPIN_TEST_SNOWFLAKE_STAGE_URL").unwrap();
        let config = hoppin_snowflake::SnowflakeConfig::from_env().unwrap();
        let table = format!("HOPPIN_BULK_TEST_{:016X}", fastrand::u64(..));
        struct Cleanup {
            config: hoppin_snowflake::SnowflakeConfig,
            table: String,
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
            }
        }
        let _cleanup = Cleanup {
            config: config.clone(),
            table: table.clone(),
        };
        let rt = runtime().unwrap();
        let mut session = rt.block_on(hoppin_snowflake::connect(&config)).unwrap();
        rt.block_on(session.execute(&format!(
            "CREATE TABLE {table} (ID NUMBER(38,0), TXT VARCHAR, AMOUNT NUMBER(38,2))"
        )))
        .unwrap();
        let schema = Schema::new(
            ["ID", "TXT", "AMOUNT"]
                .into_iter()
                .map(|c| Field::new(c, DataType::String))
                .collect(),
        );
        let row = |id: &str, text: Option<&str>, amount: &str| Row {
            row: 1,
            values: vec![
                Value::Text(id.into()),
                text.map_or(Value::Null, |v| Value::Text(v.into())),
                Value::Text(amount.into()),
            ],
        };
        let writer = |mode: Option<MergeMode>, url: String| {
            DbWriter::start(
                "snowflake://",
                &table,
                Write {
                    mode,
                    keys: if mode.is_some() {
                        vec!["ID".into()]
                    } else {
                        vec![]
                    },
                    stage: Some(stage.clone()),
                    stage_url: Some(url),
                    ..Write::default()
                },
                "test",
            )
        };
        let mut append = writer(None, stage_url.clone());
        append.begin(&schema).unwrap();
        append
            .write(row(
                "1",
                Some("日本語,\"quoted\"\nline"),
                "123456789012345678901234567890123456.78",
            ))
            .unwrap();
        append.write(row("2", Some(""), "0.00")).unwrap();
        append.write(row("3", None, "-1.25")).unwrap();
        assert_eq!(append.commit().unwrap(), 3);
        assert_eq!(rt.block_on(session.query_i64(&format!("SELECT COUNT(*) FROM {table} WHERE (ID=1 AND TXT='日本語,\"quoted\"\nline' AND AMOUNT=123456789012345678901234567890123456.78) OR (ID=2 AND TXT='' AND AMOUNT=0) OR (ID=3 AND TXT IS NULL AND AMOUNT=-1.25)"))).unwrap(), 3);
        let mut upsert = writer(Some(MergeMode::Upsert), stage_url.clone());
        upsert.begin(&schema).unwrap();
        upsert.write(row("1", Some("updated"), "42.00")).unwrap();
        upsert.write(row("4", Some("new"), "7.00")).unwrap();
        assert_eq!(upsert.commit().unwrap(), 2);
        assert_eq!(rt.block_on(session.query_i64(&format!("SELECT COUNT(*) FROM {table} WHERE (ID=1 AND TXT='updated' AND AMOUNT=42) OR (ID=4 AND TXT='new' AND AMOUNT=7)"))).unwrap(), 2);
        let mut aborted = writer(None, stage_url.clone());
        aborted.begin(&schema).unwrap();
        aborted.write(row("5", Some("abort"), "1")).unwrap();
        aborted.prepare().unwrap();
        aborted.abort();
        assert_eq!(
            rt.block_on(session.query_i64(&format!("SELECT COUNT(*) FROM {table} WHERE ID=5")))
                .unwrap(),
            0
        );
        let pipeline = format!(
            r#"
format = 1
[[steps]]
name = "input"
type = "data-grid"
columns = ["ID", "TXT", "AMOUNT"]
rows = [["7", "pipeline", "9.25"]]
[[steps]]
name = "output"
type = "db-output"
url = "snowflake://"
table = "{table}"
stage = "{stage}"
stage-url = "{stage_url}"
"#
        );
        let definition = crate::definition::parse(&pipeline).unwrap();
        crate::runner::run(&definition, &crate::runner::RunOptions::default()).unwrap();
        assert_eq!(
            rt.block_on(session.query_i64(&format!(
                "SELECT COUNT(*) FROM {table} WHERE ID=7 AND TXT='pipeline' AND AMOUNT=9.25"
            )))
            .unwrap(),
            1
        );
        let mut wrong_url = writer(None, format!("{stage_url}-wrong"));
        wrong_url.begin(&schema).unwrap();
        wrong_url.write(row("6", Some("wrong"), "1")).unwrap();
        assert!(wrong_url.commit().unwrap_err().contains("does not match"));
        assert_eq!(
            rt.block_on(session.query_i64(&format!("SELECT COUNT(*) FROM {table}")))
                .unwrap(),
            5
        );
    }

    #[test]
    fn live_snowflake_key_modes_check_and_commit() {
        use hoppin_core::data::{DataType, Field};
        use hoppin_snowflake::Executor;
        if std::env::var("HOPPIN_TEST_SNOWFLAKE").as_deref() != Ok("1") {
            return;
        }
        let config = hoppin_snowflake::SnowflakeConfig::from_env().unwrap();
        let table = format!("HOPPIN_MERGE_TEST_{:016X}", fastrand::u64(..));
        struct Cleanup {
            config: hoppin_snowflake::SnowflakeConfig,
            table: String,
        }
        impl Drop for Cleanup {
            fn drop(&mut self) {
                if let Ok(rt) = runtime() {
                    rt.block_on(async {
                        if let Ok(mut session) = hoppin_snowflake::connect(&self.config).await {
                            let _ = session
                                .execute(&format!("DROP TABLE IF EXISTS {}", self.table))
                                .await;
                        }
                    });
                }
            }
        }
        let _cleanup = Cleanup {
            config: config.clone(),
            table: table.clone(),
        };
        let rt = runtime().unwrap();
        let mut session = rt.block_on(hoppin_snowflake::connect(&config)).unwrap();
        rt.block_on(session.execute(&format!(
            "CREATE TABLE {table} (ID NUMBER, PART VARCHAR, V VARCHAR, PRIMARY KEY (ID, PART))"
        )))
        .unwrap();
        rt.block_on(session.execute(&format!(
            "INSERT INTO {table} VALUES (1, 'a', 'old'), (2, 'b', 'stay')"
        )))
        .unwrap();
        let schema = Schema::new(
            ["ID", "PART", "V"]
                .into_iter()
                .map(|c| Field::new(c, DataType::String))
                .collect(),
        );
        let row = |id: &str, part: &str, v: &str| Row {
            row: 1,
            values: vec![
                Value::Text(id.into()),
                Value::Text(part.into()),
                Value::Text(v.into()),
            ],
        };
        let writer = |mode, keys: Vec<String>| {
            DbWriter::start(
                "snowflake://",
                &table,
                Write {
                    mode: Some(mode),
                    keys,
                    ..Write::default()
                },
                "test",
            )
        };
        let mut upsert = writer(MergeMode::Upsert, Vec::new());
        upsert.begin(&schema).unwrap();
        upsert.write(row("1", "a", "更新")).unwrap();
        upsert.write(row("3", "c", "new")).unwrap();
        assert_eq!(upsert.commit().unwrap(), 2);
        assert_eq!(
            rt.block_on(session.query_i64(&format!(
                "SELECT COUNT(*) FROM {table} WHERE (ID=1 AND V='更新') OR (ID=3 AND V='new')"
            )))
            .unwrap(),
            2
        );
        let keys = vec!["ID".into(), "PART".into()];
        let mut duplicate = writer(MergeMode::Upsert, keys.clone());
        duplicate.begin(&schema).unwrap();
        duplicate.write(row("4", "d", "first")).unwrap();
        duplicate.write(row("4", "d", "second")).unwrap();
        assert!(duplicate.commit().unwrap_err().contains("duplicate keys"));
        assert_eq!(
            rt.block_on(session.query_i64(&format!("SELECT COUNT(*) FROM {table} WHERE ID=4")))
                .unwrap(),
            0
        );
        rt.block_on(session.execute(&format!(
            "INSERT INTO {table} VALUES (1, 'a', 'duplicate target')"
        )))
        .unwrap();
        for mode in [
            MergeMode::Upsert,
            MergeMode::Update,
            MergeMode::Delete,
            MergeMode::InsertNew,
        ] {
            let mut output = writer(mode, keys.clone());
            output.begin(&schema).unwrap();
            output.write(row("1", "a", "must not change")).unwrap();
            assert!(
                output
                    .commit()
                    .unwrap_err()
                    .contains("target has duplicate matching keys")
            );
        }
        assert_eq!(rt.block_on(session.query_i64(&format!(
            "SELECT COUNT(*) FROM {table} WHERE ID=1 AND PART='a' AND V IN ('更新', 'duplicate target')"
        ))).unwrap(), 2);
        rt.block_on(session.execute(&format!(
            "DELETE FROM {table} WHERE ID=1 AND PART='a' AND V='duplicate target'"
        )))
        .unwrap();
        let mut missing = writer(MergeMode::Update, keys.clone());
        missing.begin(&schema).unwrap();
        missing.write(row("1", "a", "bad")).unwrap();
        missing.write(row("9", "z", "missing")).unwrap();
        assert!(missing.commit().unwrap_err().contains("no matching key"));
        assert_eq!(
            rt.block_on(session.query_i64(&format!(
                "SELECT COUNT(*) FROM {table} WHERE ID=1 AND V='更新'"
            )))
            .unwrap(),
            1
        );
        let mut insert = writer(MergeMode::InsertNew, keys.clone());
        insert.begin(&schema).unwrap();
        insert.write(row("1", "a", "not updated")).unwrap();
        insert.write(row("4", "d", "added")).unwrap();
        insert.commit().unwrap();
        assert_eq!(
            rt.block_on(session.query_i64(&format!(
                "SELECT COUNT(*) FROM {table} WHERE (ID=1 AND V='更新') OR (ID=4 AND V='added')"
            )))
            .unwrap(),
            2
        );
        let mut aborted = writer(MergeMode::Upsert, keys.clone());
        aborted.begin(&schema).unwrap();
        aborted.write(row("1", "a", "cancelled")).unwrap();
        aborted.prepare().unwrap();
        aborted.abort();
        assert_eq!(
            rt.block_on(session.query_i64(&format!(
                "SELECT COUNT(*) FROM {table} WHERE ID=1 AND V='更新'"
            )))
            .unwrap(),
            1
        );
        let pipeline = format!(
            r#"
format = 1
[[steps]]
name = "input"
type = "data-grid"
columns = ["ID", "PART", "V"]
rows = [["1", "a", "pipeline"], ["5", "e", "新規"]]
[[steps]]
name = "output"
type = "db-output"
url = "snowflake://"
table = "{table}"
mode = "upsert"
keys = ["ID", "PART"]
"#
        );
        let definition = crate::definition::parse(&pipeline).unwrap();
        crate::runner::run(&definition, &crate::runner::RunOptions::default()).unwrap();
        assert_eq!(
            rt.block_on(session.query_i64(&format!(
                "SELECT COUNT(*) FROM {table} WHERE (ID=1 AND V='pipeline') OR (ID=5 AND V='新規')"
            )))
            .unwrap(),
            2
        );
        let mut delete = writer(MergeMode::Delete, keys);
        delete.begin(&schema).unwrap();
        delete.write(row("2", "b", "ignored")).unwrap();
        delete.commit().unwrap();
        assert_eq!(
            rt.block_on(session.query_i64(&format!("SELECT COUNT(*) FROM {table} WHERE ID=2")))
                .unwrap(),
            0
        );
        // NULL key components use SQL equality and therefore do not match.
        let null_table = format!("{table}_NULLS");
        let _null_cleanup = Cleanup {
            config: config.clone(),
            table: null_table.clone(),
        };
        rt.block_on(session.execute(&format!(
            "CREATE TABLE {null_table} (ID NUMBER, PART VARCHAR, V VARCHAR)"
        )))
        .unwrap();
        rt.block_on(session.execute(&format!(
            "INSERT INTO {null_table} VALUES (NULL, 'a', 'before')"
        )))
        .unwrap();
        let mut null_upsert = DbWriter::start(
            "snowflake://",
            &null_table,
            Write {
                mode: Some(MergeMode::Upsert),
                keys: vec!["ID".into(), "PART".into()],
                ..Write::default()
            },
            "test",
        );
        null_upsert.begin(&schema).unwrap();
        null_upsert
            .write(Row {
                row: 1,
                values: vec![
                    Value::Null,
                    Value::Text("a".into()),
                    Value::Text("after".into()),
                ],
            })
            .unwrap();
        null_upsert.commit().unwrap();
        assert_eq!(
            rt.block_on(session.query_i64(&format!(
                "SELECT COUNT(*) FROM {null_table} WHERE ID IS NULL"
            )))
            .unwrap(),
            2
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
    fn snowflake_column_metadata_is_ordered_and_required() {
        struct Metadata(Option<Vec<String>>);
        impl hoppin_snowflake::Executor for Metadata {
            async fn execute(&mut self, _: &str) -> Result<(), hoppin_snowflake::exec::ExecError> {
                unreachable!()
            }
            async fn execute_bound(
                &mut self,
                _: &str,
                _: Vec<Option<String>>,
            ) -> Result<(), hoppin_snowflake::exec::ExecError> {
                unreachable!()
            }
            async fn query_i64(
                &mut self,
                _: &str,
            ) -> Result<i64, hoppin_snowflake::exec::ExecError> {
                unreachable!()
            }
            async fn query_strings(
                &mut self,
                _: &str,
            ) -> Result<Option<Vec<String>>, hoppin_snowflake::exec::ExecError> {
                Ok(self.0.clone())
            }
        }
        let rt = runtime().unwrap();
        let names = vec!["JSON".into(), "名\"前".into()];
        let mut metadata = Metadata(Some(vec![
            r#"["名\"前","BINARY"]"#.into(),
            r#"["JSON","VARIANT"]"#.into(),
        ]));
        assert_eq!(
            rt.block_on(snowflake_output_types(&mut metadata, "T", &names))
                .unwrap(),
            ["VARIANT", "BINARY"]
        );
        assert!(
            rt.block_on(snowflake_output_types(&mut Metadata(None), "T", &names))
                .is_err()
        );
        assert!(
            rt.block_on(snowflake_output_types(
                &mut Metadata(Some(vec![])),
                "T",
                &names
            ))
            .is_err()
        );
        assert!(
            rt.block_on(snowflake_output_types(
                &mut Metadata(Some(vec!["bad".into()])),
                "T",
                &names
            ))
            .is_err()
        );
    }

    #[test]
    fn snowflake_insert_parses_complex_types_and_preserves_nulls() {
        let types = vec![
            "TEXT".into(),
            "VARIANT".into(),
            "OBJECT".into(),
            "ARRAY".into(),
            "BINARY".into(),
        ];
        let sql = snowflake_insert_sql("T", "C1,C2,C3,C4,C5", "(?,?,?,?,?)", 2, Some(&types));
        assert_eq!(
            sql,
            "INSERT INTO T (C1,C2,C3,C4,C5) SELECT column1, PARSE_JSON(column2), PARSE_JSON(column3)::OBJECT, PARSE_JSON(column4)::ARRAY, TO_BINARY(column5, 'HEX') FROM VALUES (?,?,?,?,?), (?,?,?,?,?)"
        );
        assert_eq!(
            snowflake_insert_sql("T", "C", "(?)", 1, None),
            "INSERT INTO T (C) VALUES (?)"
        );
    }

    #[test]
    fn live_snowflake_type_round_trip() {
        use hoppin_snowflake::Executor;
        if std::env::var("HOPPIN_TEST_SNOWFLAKE").as_deref() != Ok("1") {
            return;
        }
        let config = hoppin_snowflake::SnowflakeConfig::from_env().unwrap();
        let table = format!("HOPPIN_TYPES_TEST_{:016X}", fastrand::u64(..));
        struct Cleanup {
            config: hoppin_snowflake::SnowflakeConfig,
            table: String,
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
            }
        }
        let _cleanup = Cleanup {
            config: config.clone(),
            table: table.clone(),
        };
        let rt = runtime().unwrap();
        let mut session = rt.block_on(hoppin_snowflake::connect(&config)).unwrap();
        rt.block_on(session.execute(&format!("CREATE TABLE {table} (N NUMBER(38,0), D NUMBER(38,9), DAY DATE, TM TIME(9), NTZ TIMESTAMP_NTZ(9), LTZ TIMESTAMP_LTZ(9), TZ TIMESTAMP_TZ(9), FLAG BOOLEAN, BIN BINARY, V VARIANT, O OBJECT, A ARRAY, TXT VARCHAR, EMPTY_TEXT VARCHAR, MISSING VARCHAR)"))).unwrap();
        let query = r#"SELECT 12345678901234567890123456789012345678::NUMBER(38,0) N,
            12345678901234567890123456789.123456789::NUMBER(38,9) D,
            TO_DATE('2026-12-19') DAY, TO_TIME('12:34:56.123456789') TM,
            TO_TIMESTAMP_NTZ('2026-12-19 12:34:56.123456789') NTZ,
            TO_TIMESTAMP_LTZ('2026-12-19 12:34:56.123456789 +09:00') LTZ,
            TO_TIMESTAMP_TZ('2026-12-19 12:34:56.123456789 +09:00') TZ,
            TRUE FLAG, TO_BINARY('00ABFF', 'HEX') BIN,
            PARSE_JSON('{"x":"日本語","n":123456789012345678901234567890}') V,
            OBJECT_CONSTRUCT('k', '中文') O, PARSE_JSON('["한글",7,null]')::ARRAY A,
            '日本語中文한글' TXT, '' EMPTY_TEXT, NULL::VARCHAR MISSING"#;
        let mut source = open_source("snowflake://", Some(query), None, None).unwrap();
        let row = match source.next_item().unwrap() {
            Some(Item::Row(row)) => row,
            other => panic!("expected one row, got {other:?}"),
        };
        assert!(source.next_item().unwrap().is_none());
        let mut modes = vec![Write::default()];
        if let (Ok(stage), Ok(stage_url)) = (
            std::env::var("HOPPIN_TEST_SNOWFLAKE_STAGE"),
            std::env::var("HOPPIN_TEST_SNOWFLAKE_STAGE_URL"),
        ) {
            modes.push(Write {
                stage: Some(stage),
                stage_url: Some(stage_url),
                ..Write::default()
            });
        }
        for mode in &modes {
            let mut output =
                DbWriter::start("snowflake://", &table, mode.clone(), "round-trip test");
            output.begin(source.schema()).unwrap();
            output.write(row.clone()).unwrap();
            output.commit().unwrap();
            for (index, value) in [(9, "not json"), (10, "[1]"), (11, "{}"), (8, "not hex")] {
                let mut bad = row.clone();
                bad.values[index] = Value::Text(value.into());
                let mut output =
                    DbWriter::start("snowflake://", &table, mode.clone(), "bad type test");
                output.begin(source.schema()).unwrap();
                output.write(bad).unwrap();
                assert!(
                    output.commit().is_err(),
                    "invalid value accepted for column {index}"
                );
            }
        }
        let verify = format!(
            r#"SELECT COUNT(*) FROM {table} WHERE
            N=12345678901234567890123456789012345678 AND D=12345678901234567890123456789.123456789
            AND DAY='2026-12-19'::DATE AND TM='12:34:56.123456789'::TIME
            AND NTZ='2026-12-19 12:34:56.123456789'::TIMESTAMP_NTZ
            AND LTZ='2026-12-19 12:34:56.123456789 +09:00'::TIMESTAMP_LTZ
            AND TZ='2026-12-19 12:34:56.123456789 +09:00'::TIMESTAMP_TZ
            AND FLAG AND BIN=TO_BINARY('00ABFF','HEX') AND V:x::STRING='日本語'
            AND V:n::NUMBER(30,0)=123456789012345678901234567890
            AND O:k::STRING='中文' AND A[0]::STRING='한글' AND A[1]::NUMBER=7
            AND IS_NULL_VALUE(A[2]) AND TXT='日本語中文한글' AND EMPTY_TEXT='' AND MISSING IS NULL"#
        );
        assert_eq!(
            rt.block_on(session.query_i64(&verify)).unwrap(),
            modes.len() as i64
        );
        assert_eq!(
            rt.block_on(session.query_i64(&format!("SELECT COUNT(*) FROM {table}")))
                .unwrap(),
            modes.len() as i64
        );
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

#[cfg(test)]
mod integer_bound_tests {
    use super::{fixed_char_compatible, integer_bounds, strict_input_compatible};
    use hoppin_core::data::Value;
    use hoppin_core::date::Date;
    use hoppin_core::sql::{ColumnType, Dialect};

    #[test]
    fn atomic_fixed_char_requires_exact_width_without_trailing_space() {
        assert!(fixed_char_compatible(&Value::Null, 2));
        assert!(fixed_char_compatible(&Value::Text("東京".into()), 2));
        assert!(!fixed_char_compatible(&Value::Text("東".into()), 2));
        assert!(!fixed_char_compatible(&Value::Text("東 ".into()), 2));
        assert!(!fixed_char_compatible(&Value::Text("東京都".into()), 2));
        assert!(!fixed_char_compatible(&Value::Int(12), 2));
    }

    #[test]
    fn atomic_typed_values_require_compatible_families() {
        let date = Value::Date(Date::new(2026, 12, 20).unwrap());
        for numeric in [
            ColumnType::Integer,
            ColumnType::Decimal {
                precision: None,
                scale: None,
            },
            ColumnType::Float,
        ] {
            assert!(!strict_input_compatible(numeric, &date));
            assert!(!strict_input_compatible(numeric, &Value::Bool(true)));
            assert!(strict_input_compatible(numeric, &Value::Int(1)));
            assert!(strict_input_compatible(numeric, &Value::Text("1".into())));
            assert!(strict_input_compatible(numeric, &Value::Null));
        }
        for temporal in [ColumnType::Date, ColumnType::Timestamp] {
            assert!(!strict_input_compatible(temporal, &Value::Int(20261220)));
            assert!(!strict_input_compatible(temporal, &Value::Bool(true)));
            assert!(strict_input_compatible(temporal, &date));
            assert!(strict_input_compatible(
                temporal,
                &Value::Text("2026-12-20".into())
            ));
            assert!(strict_input_compatible(temporal, &Value::Null));
        }
    }

    #[test]
    fn atomic_integer_bounds_cover_signed_unsigned_and_sqlite_affinity() {
        assert_eq!(
            integer_bounds(Dialect::Postgres, "smallint"),
            Some((-32768, 32767))
        );
        assert_eq!(
            integer_bounds(Dialect::Postgres, "integer"),
            Some((i32::MIN as i128, i32::MAX as i128))
        );
        assert_eq!(
            integer_bounds(Dialect::Postgres, "bigint"),
            Some((i64::MIN as i128, i64::MAX as i128))
        );
        assert_eq!(
            integer_bounds(Dialect::MySql, "tinyint unsigned"),
            Some((0, 255))
        );
        assert_eq!(
            integer_bounds(Dialect::MySql, "mediumint(8) unsigned"),
            Some((0, 16_777_215))
        );
        assert_eq!(
            integer_bounds(Dialect::MySql, "int unsigned"),
            Some((0, u32::MAX as i128))
        );
        assert_eq!(
            integer_bounds(Dialect::MySql, "bigint unsigned"),
            Some((0, u64::MAX as i128))
        );
        assert_eq!(
            integer_bounds(Dialect::Sqlite, "SMALLINT"),
            Some((i64::MIN as i128, i64::MAX as i128))
        );
        assert_eq!(integer_bounds(Dialect::MySql, "unknown"), None);
    }
}
