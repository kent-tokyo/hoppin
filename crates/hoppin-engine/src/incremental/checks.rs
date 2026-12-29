//! What a run checks before it commits anything.

use super::*;

pub(super) fn supported(url: &str) -> bool {
    ["sqlite:", "postgres:", "postgresql:", "mysql:"]
        .iter()
        .any(|prefix| url.starts_with(prefix))
}

pub(super) fn mysql_cursor_kind(declared: &str) -> Option<Kind> {
    let lower = declared.trim().to_ascii_lowercase();
    let base = lower.split(['(', ' ']).next()?;
    match base {
        "tinyint" | "smallint" | "mediumint" | "int" | "integer" | "bigint" => Some(Kind::Number),
        "char" | "varchar" | "tinytext" | "text" | "mediumtext" | "longtext" | "date"
        | "datetime" | "timestamp" => Some(Kind::Text),
        _ => None,
    }
}

pub(super) fn names_match(dialect: Dialect, left: &str, right: &str) -> bool {
    left == right || (dialect != Dialect::Postgres && left.eq_ignore_ascii_case(right))
}

pub(super) fn text_key_type(dialect: Dialect, field: &hoppin_db::ColumnDef) -> bool {
    if field.ty != hoppin_core::sql::ColumnType::Other {
        return false;
    }
    let declared = field.declared.trim().to_ascii_lowercase();
    match dialect {
        Dialect::Sqlite => declared == "text" || declared.starts_with("varchar"),
        Dialect::Postgres => matches!(declared.as_str(), "text" | "character varying"),
        Dialect::MySql => declared.starts_with("varchar("),
        _ => false,
    }
}

/// Find one full, non-partial unique index that covers exactly the requested
/// columns. Text components must preserve byte-distinct values; checking each
/// component against different indexes would not establish a unique key.
pub(super) async fn safe_unique_key(
    db: &mut hoppin_db::Db,
    table: &str,
    keys: &[String],
    text_keys: &[String],
    primary: &[String],
) -> Result<bool, String> {
    let dialect = db.dialect();
    let same = |columns: &[String]| {
        columns.len() == keys.len()
            && keys.iter().all(|key| {
                columns
                    .iter()
                    .any(|column| names_match(dialect, column, key))
            })
    };
    // SQLite's INTEGER PRIMARY KEY is the rowid and has no separate index.
    if dialect == Dialect::Sqlite && text_keys.is_empty() && !primary.is_empty() && same(primary) {
        return Ok(true);
    }
    let (schema, name) = table
        .rsplit_once('.')
        .map_or((None, table), |(schema, name)| (Some(schema), name));
    let mut indexes: std::collections::BTreeMap<String, Vec<(String, String)>> =
        std::collections::BTreeMap::new();
    match dialect {
        Dialect::Sqlite => {
            let extra = schema.map_or(String::new(), |schema| {
                format!(", {}", dialect.quote_str(schema))
            });
            let rows = db.query_text(&format!("SELECT name FROM pragma_index_list({}{extra}) WHERE \"unique\" = 1 AND partial = 0", dialect.quote_str(name))).await.map_err(|e| e.to_string())?;
            for row in rows {
                let [Some(index)] = row.as_slice() else {
                    continue;
                };
                let parts = db.query_text(&format!("SELECT name, coll FROM pragma_index_xinfo({}{extra}) WHERE key = 1 ORDER BY seqno", dialect.quote_str(index))).await.map_err(|e| e.to_string())?;
                let mut columns = Vec::new();
                for part in parts {
                    match part.as_slice() {
                        [Some(column), Some(collation)] => {
                            columns.push((column.clone(), collation.clone()))
                        }
                        _ => {
                            columns.clear();
                            break;
                        }
                    }
                }
                indexes.insert(index.clone(), columns);
            }
        }
        Dialect::Postgres => {
            let schema = schema.map_or("current_schema()".to_string(), |value| {
                dialect.quote_str(value)
            });
            let query = format!(
                "SELECT i.indexrelid::text, a.attname, CASE WHEN k.collid = 0 OR co.collisdeterministic THEN 'BINARY' ELSE 'UNSAFE' END FROM pg_catalog.pg_class c JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace JOIN pg_catalog.pg_index i ON i.indrelid = c.oid AND i.indisunique AND i.indisvalid AND i.indisready AND i.indpred IS NULL AND i.indexprs IS NULL JOIN LATERAL unnest(i.indkey::smallint[], i.indcollation::oid[]) WITH ORDINALITY AS k(attnum, collid, ord) ON k.ord <= i.indnkeyatts JOIN pg_catalog.pg_attribute a ON a.attrelid = c.oid AND a.attnum = k.attnum LEFT JOIN pg_catalog.pg_collation co ON co.oid = k.collid WHERE n.nspname = {schema} AND c.relname = {} AND a.attnum > 0 AND NOT a.attisdropped ORDER BY i.indexrelid, k.ord",
                dialect.quote_str(name)
            );
            for row in db.query_text(&query).await.map_err(|e| e.to_string())? {
                if let [Some(index), Some(column), Some(quality)] = row.as_slice() {
                    indexes
                        .entry(index.clone())
                        .or_default()
                        .push((column.clone(), quality.clone()));
                }
            }
        }
        Dialect::MySql => {
            if db.version().contains("TiDB") {
                return Err("TiDB does not report how its collations compare text, so this check of the table's unique keys cannot run; incremental loads of this kind are not supported on TiDB".into());
            }
            let schema = schema.map_or("DATABASE()".to_string(), |value| dialect.quote_str(value));
            let query = format!(
                "SELECT s.index_name, s.column_name, CASE WHEN s.sub_part IS NOT NULL THEN 'PREFIX' WHEN c.character_set_name = 'utf8mb4' AND RIGHT(c.collation_name, 4) = '_bin' AND co.PAD_ATTRIBUTE = 'NO PAD' THEN 'BINARY' ELSE 'OTHER' END FROM information_schema.statistics s LEFT JOIN information_schema.columns c ON c.table_schema = s.table_schema AND c.table_name = s.table_name AND c.column_name = s.column_name LEFT JOIN information_schema.collations co ON co.collation_name = c.collation_name WHERE s.table_schema = {schema} AND s.table_name = {} AND s.non_unique = 0 ORDER BY s.index_name, s.seq_in_index",
                dialect.quote_str(name)
            );
            for row in db.query_text(&query).await.map_err(|e| e.to_string())? {
                match row.as_slice() {
                    [Some(index), Some(column), Some(quality)] => indexes
                        .entry(index.clone())
                        .or_default()
                        .push((column.clone(), quality.clone())),
                    [Some(index), _, _] => {
                        indexes
                            .entry(index.clone())
                            .or_default()
                            .push((String::new(), "UNSAFE".into()));
                    }
                    _ => {}
                }
            }
        }
        _ => return Ok(false),
    }
    Ok(indexes.values().any(|parts| {
        let names: Vec<_> = parts.iter().map(|(name, _)| name.clone()).collect();
        same(&names)
            && parts.iter().all(|(name, quality)| {
                quality != "PREFIX"
                    && (!text_keys.iter().any(|key| names_match(dialect, name, key))
                        || quality.eq_ignore_ascii_case("BINARY"))
            })
    }))
}

/// Only representations whose lexical order is the timestamp order are
/// admitted for SQLite. Fractions may have one to nine decimal digits.
pub(super) fn sqlite_timestamp(value: &str) -> bool {
    let Some(timestamp) = hoppin_core::date::parse_timestamp(value) else {
        return false;
    };
    let canonical = timestamp.to_string();
    if value.get(..19) != canonical.get(..19) {
        return false;
    }
    match value.get(19..) {
        Some("") => true,
        Some(rest) => rest.strip_prefix('.').is_some_and(|digits| {
            !digits.is_empty() && digits.len() <= 9 && digits.bytes().all(|b| b.is_ascii_digit())
        }),
        None => false,
    }
}

/// What the destination of a lookback run is like.
#[derive(Default)]
pub(super) struct LookbackTarget {
    pub(super) timestamp_precisions: Vec<(String, u32)>,
    pub(super) timezone_columns: Vec<String>,
    pub(super) text_lengths: Vec<(String, u32)>,
    pub(super) case_insensitive_output: bool,
    pub(super) text_primary_keys: Vec<String>,
}

/// Refuses a lookback run whose source column or destination table cannot
/// keep its promises.
#[allow(clippy::too_many_arguments)]
pub(super) fn check_lookback_target(
    runtime: &tokio::runtime::Runtime,
    dialect: Dialect,
    column: &str,
    mysql_types: &[hoppin_db::ColumnDef],
    pk: &[String],
    output_url: &str,
    output_table: &str,
    write: &Write,
) -> Result<LookbackTarget, String> {
    let mut timestamp_precisions: Vec<(String, u32)> = Vec::new();
    let mut timezone_columns: Vec<String> = Vec::new();
    let mut text_lengths: Vec<(String, u32)> = Vec::new();
    let mut text_primary_keys: Vec<String> = Vec::new();
    let column_def = mysql_types
        .iter()
        .find(|item| names_match(dialect, &item.name, column))
        .ok_or("lookback timestamp column not found")?;
    let declared = column_def.declared.to_ascii_lowercase();
    let is_timestamp = match dialect {
        Dialect::Sqlite => matches!(declared.as_str(), "text" | "timestamp" | "datetime"),
        Dialect::Postgres => declared == "timestamp without time zone",
        Dialect::MySql => declared.starts_with("datetime"),
        _ => false,
    };
    if !is_timestamp {
        return Err("atomic lookback requires a timestamp column without a time zone".into());
    }
    let (target_pk, target_types, output_dialect, precision_rows) = runtime.block_on(async {
            let mut output = db_step::connect(output_url).await?;
            let keys = output.primary_key(output_table).await.map_err(|e| e.to_string())?;
            let types = output.column_defs(output_table).await.map_err(|e| e.to_string())?;
            let output_dialect = output.dialect();
            let precision_rows = if matches!(output_dialect, Dialect::Postgres | Dialect::MySql) {
                let (schema, table) = output_table.rsplit_once('.').map_or((None, output_table), |(schema, table)| (Some(schema), table));
                let default_schema = if output_dialect == Dialect::Postgres { "current_schema()" } else { "DATABASE()" };
                let schema = schema.map_or(default_schema.to_string(), |schema| output_dialect.quote_str(schema));
                let cast = if output_dialect == Dialect::Postgres { "TEXT" } else { "CHAR" };
                let query = format!("SELECT column_name, CAST(datetime_precision AS {cast}) FROM information_schema.columns WHERE table_schema = {schema} AND table_name = {}", output_dialect.quote_str(table));
                output.query_text(&query).await.map_err(|e| e.to_string())?
            } else { Vec::new() };
            Ok::<_, String>((keys, types, output_dialect, precision_rows))
        })?;
    let case_insensitive_output = output_dialect != Dialect::Postgres;
    for field in &target_types {
        if field.ty == hoppin_core::sql::ColumnType::Other
            && let Some(length) = field.length
        {
            text_lengths.push((field.name.clone(), length));
        }
        let declared = field.declared.to_ascii_lowercase();
        if (output_dialect == Dialect::Postgres && declared == "timestamp with time zone")
            || (output_dialect == Dialect::MySql && declared.starts_with("timestamp"))
        {
            timezone_columns.push(field.name.clone());
            continue;
        }
        if !matches!(field.ty, hoppin_core::sql::ColumnType::Timestamp { .. }) {
            continue;
        }
        let precision = if output_dialect == Dialect::Sqlite {
            9
        } else {
            precision_rows
                .iter()
                .find_map(|row| match row.as_slice() {
                    [Some(name), Some(precision)]
                        if names_match(output_dialect, name, &field.name) =>
                    {
                        precision.trim().parse::<u32>().ok()
                    }
                    _ => None,
                })
                .filter(|precision| *precision <= 9)
                .ok_or_else(|| {
                    format!("cannot determine timestamp precision for `{}`", field.name)
                })?
        };
        timestamp_precisions.push((field.name.clone(), precision));
    }
    let output_keys = if write.keys.is_empty() {
        &target_pk
    } else {
        &write.keys
    };
    let same = |a: &[String], b: &[String]| {
        !a.is_empty()
            && a.len() == b.len()
            && a.iter().all(|x| {
                b.iter().any(|y| {
                    if dialect == Dialect::Postgres || output_dialect == Dialect::Postgres {
                        x == y
                    } else {
                        x.eq_ignore_ascii_case(y)
                    }
                })
            })
    };
    if !write.update.is_empty() {
        return Err("atomic lookback requires all non-key columns to be updated".into());
    }
    if !same(pk, output_keys) {
        return Err("atomic lookback requires output keys matching the source primary key".into());
    }
    // A text key is safe only when the target's primary index cannot
    // collapse distinct values. The merge itself uses binary key equality.
    for key in pk {
        let input = mysql_types
            .iter()
            .find(|field| names_match(dialect, &field.name, key))
            .ok_or_else(|| format!("source primary key `{key}` is missing"))?;
        let target = target_types
            .iter()
            .find(|field| names_match(output_dialect, &field.name, key))
            .ok_or_else(|| format!("destination primary key `{key}` is missing"))?;
        if input.ty == hoppin_core::sql::ColumnType::Integer
            && target.ty == hoppin_core::sql::ColumnType::Integer
        {
            continue;
        }
        if text_key_type(dialect, input) && text_key_type(output_dialect, target) {
            text_primary_keys.push(key.clone());
            continue;
        }
        return Err(format!(
            "atomic lookback cannot preserve primary key `{key}` across these types or collations"
        ));
    }
    let safe = runtime.block_on(async {
        let mut output = db_step::connect(output_url).await?;
        safe_unique_key(
            &mut output,
            output_table,
            output_keys,
            &text_primary_keys,
            &target_pk,
        )
        .await
    })?;
    if !safe {
        return Err(
            "atomic lookback requires a matching full unique index with safe types or collations"
                .into(),
        );
    }
    Ok(LookbackTarget {
        timestamp_precisions,
        timezone_columns,
        text_lengths,
        case_insensitive_output,
        text_primary_keys,
    })
}

/// Reads the source before any commit: every cursor value must be one the
/// checkpoint can resume from.
pub(super) fn check_source_values(
    dialect: Dialect,
    input_url: &str,
    input_table: &str,
    column: &str,
    cursor_columns: &[&String],
    pk: &[String],
    text_primary_keys: &[String],
) -> Result<(), String> {
    let source_column = |name: &str| format!("hoppin_input.{}", dialect.quote_ident(name));
    // Reject NULL cursor values before writing any page: ordering NULLs
    // cannot be resumed using the tuple checkpoint.
    let mut invalid = cursor_columns
        .iter()
        .map(|name| format!("{} IS NULL", source_column(name)))
        .collect::<Vec<_>>();
    if dialect == Dialect::Sqlite {
        // SQLite integer affinity permits text in a composite primary key.
        // Do not let target coercion collapse distinct source keys.
        invalid.extend(pk.iter().map(|name| {
            let storage = if text_primary_keys
                .iter()
                .any(|key| key.eq_ignore_ascii_case(name))
            {
                "text"
            } else {
                "integer"
            };
            format!("typeof({}) <> '{storage}'", source_column(name))
        }));
    }
    let invalid = invalid.join(" OR ");
    let query = format!(
        "SELECT * FROM {} AS hoppin_input WHERE {invalid} LIMIT 1",
        dialect.quote_name(input_table)
    );
    let mut check = db_step::open_source(input_url, Some(&query), None, None)?;
    if check.next_item().map_err(|e| e.to_string())?.is_some() {
        return Err(
                "atomic lookback requires non-NULL timestamps and primary key values with the declared storage type".into(),
            );
    }
    drop(check);
    if dialect == Dialect::Sqlite {
        // SQLite TEXT timestamps are ordered lexically. Validate every
        // value before any commit so mixed separators, storage classes,
        // offsets, or invalid dates cannot change the cursor order.
        let col = source_column(column);
        let query = format!(
            "SELECT CAST({col} AS TEXT), typeof({col}) FROM {} AS hoppin_input",
            dialect.quote_name(input_table)
        );
        let mut values = db_step::open_source(input_url, Some(&query), None, None)?;
        while let Some(item) = values.next_item().map_err(|e| e.to_string())? {
            let Item::Row(row) = item else {
                return Err("source rejected a timestamp".into());
            };
            match row.values.as_slice() {
                [Value::Text(value), Value::Text(storage)]
                    if storage == "text" && sqlite_timestamp(value) => {}
                _ => {
                    return Err("atomic lookback requires canonical SQLite TEXT timestamps".into());
                }
            }
        }
    }
    Ok(())
}
