//! `db-input`: reading from a database.

use super::*;

/// Atomic upserts may convert text and compatible numeric/temporal values,
/// but must not rely on database-specific implicit cross-family casts.
pub(super) fn strict_input_compatible(ty: ColumnType, value: &Value) -> bool {
    match ty {
        ColumnType::Integer | ColumnType::Decimal { .. } | ColumnType::Float => matches!(
            value,
            Value::Null | Value::Text(_) | Value::Int(_) | Value::Decimal(_) | Value::Float(_)
        ),
        ColumnType::Date | ColumnType::Timestamp { .. } => matches!(
            value,
            Value::Null | Value::Text(_) | Value::Date(_) | Value::Timestamp(_)
        ),
        ColumnType::Other | ColumnType::TextTime { .. } => true,
    }
}

/// Fixed-width CHAR may pad short values or trim trailing spaces on read.
/// Restrict atomic writes to strings that survive either behavior unchanged.
pub(super) fn fixed_char_compatible(value: &Value, length: u32) -> bool {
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
    if hoppin_snowflake::is_url(url) {
        let sql = match (query, table) {
            (Some(query), _) => query.to_string(),
            (None, Some(table)) => format!(
                "SELECT * FROM {}",
                hoppin_snowflake::replace::quote_name(table)
            ),
            (None, None) => return Err("Snowflake input needs a query or table".into()),
        };
        let name = table.unwrap_or("Snowflake query").to_string();
        let url = url.to_string();
        let table = table.map(str::to_string);
        let point_db = point.clone();
        let (tx, rx) = sync_channel(QUEUE);
        thread::spawn(move || {
            let result = runtime().and_then(|rt| rt.block_on(async {
                use hoppin_snowflake::Executor;
                use hoppin_snowflake::replace::{quote_ident, quote_name, quote_str};
                let config = hoppin_snowflake::SnowflakeConfig::from_url(&url).map_err(|e| e.to_string())?;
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
                                (Dialect::Oracle, Kind::Zoned) => format!(
                                    "TO_TIMESTAMP_TZ({}, 'YYYY-MM-DD HH24:MI:SS.FFTZH:TZM')",
                                    d.quote_str(v)
                                ),
                                _ => d.quote_str(v),
                            }
                        };
                        // Read as text with an offset, which only orders
                        // by the moment it names.
                        if d == Dialect::Oracle {
                            p.zoned_columns(db.zoned_columns(&sql).map_err(|e| e.to_string())?);
                        }
                        if d.text_order_utf16() {
                            p.utf16_text();
                        }
                        if d == Dialect::Sqlite {
                            let schema = db.describe(&sql).await.map_err(|e| e.to_string())?;
                            p.free_form_times(
                                schema
                                    .fields
                                    .iter()
                                    .filter(|f| f.ty == hoppin_core::data::DataType::Timestamp)
                                    .map(|f| f.name.clone())
                                    .collect(),
                            );
                        }
                        let floats = db
                            .single_float_columns(&sql)
                            .await
                            .map_err(|e| e.to_string())?;
                        let ident = |c: &str| {
                            let quoted = d.quote_ident(c);
                            if floats.iter().any(|f| f.eq_ignore_ascii_case(c)) {
                                db.as_read(&quoted)
                            } else {
                                quoted
                            }
                        };
                        match p.condition(ident, lit, |e| d.binary_text(e))? {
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

pub(super) fn validate_snowflake_checkpoint(
    point: &crate::checkpoint::Point,
) -> Result<(), String> {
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

pub(super) fn watch_source(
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
pub(super) struct Watch {
    pub(super) inner: RecvSource,
    pub(super) column: usize,
    pub(super) key: Vec<usize>,
    pub(super) point: crate::checkpoint::Point,
    pub(super) require_key_non_null: bool,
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
