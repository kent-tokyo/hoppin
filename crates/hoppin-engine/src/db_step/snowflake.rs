//! Loading into Snowflake.

use super::*;
use hoppin_snowflake::exec::insert_sql as snowflake_insert_sql;

/// Read column types together with their names, preserving quoted names.
/// Fail closed when metadata is unavailable: an unknown binary or JSON type
/// must not be silently coerced according to session-specific settings.
pub(super) async fn snowflake_output_types<E: hoppin_snowflake::Executor>(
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

/// Snowflake's casts from VARIANT to OBJECT/ARRAY return NULL for a
/// mismatched type, so check before sending instead of losing data silently.
pub(super) fn validate_snowflake_complex_row(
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
pub(super) struct SnowflakeRows<'a> {
    pub(super) source: &'a mut RecvSource,
    pub(super) columns: Vec<String>,
    pub(super) types: Vec<ColumnType>,
    pub(super) totals: &'a mut super::totals::Totals,
}

/// Fit text values to the target's column types, so that Snowflake cannot
/// round or truncate them unnoticed. Typed values are left as they are, as
/// for the other databases.
pub(super) fn fit_snowflake_row(
    row: &mut Row,
    columns: &[String],
    types: &[ColumnType],
) -> Result<(), String> {
    for (i, (value, ty)) in row.values.iter_mut().zip(types).enumerate() {
        if let Value::Text(text) = value {
            *text = hoppin_snowflake::values::fit_text(*ty, &Default::default(), text)
                .map_err(|why| format!("row {}, column {}: {why}", row.row, columns[i]))?;
        }
    }
    Ok(())
}

impl hoppin_snowflake::RowSource for SnowflakeRows<'_> {
    fn columns(&self) -> &[String] {
        &self.columns
    }
    fn next_row(&mut self) -> Result<Option<Vec<Option<String>>>, String> {
        match self.source.next_item().map_err(|e| e.to_string())? {
            Some(Item::Row(mut row)) => {
                if row.values.len() != self.columns.len() {
                    return Err(format!(
                        "row {} has {} values, expected {}",
                        row.row,
                        row.values.len(),
                        self.columns.len()
                    ));
                }
                self.totals.observe(&row)?;
                fit_snowflake_row(&mut row, &self.columns, &self.types)?;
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

pub(super) async fn load_snowflake(
    url: String,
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
    let config = hoppin_snowflake::SnowflakeConfig::from_url(&url).map_err(|e| e.to_string())?;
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
    let types = hoppin_snowflake::values::column_types(&mut session, &table, &columns)
        .await?
        .unwrap_or_else(|| vec![ColumnType::Other; columns.len()]);
    let mut totals = super::totals::Totals::new(&columns, &types, &how.sum_columns)?;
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
    for name in &how.replace_by {
        if !columns.contains(name) {
            return Err(format!("replace-by column {name:?} is not in the input"));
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
                types: types.clone(),
                totals: &mut totals,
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
                    Some(Item::Row(mut row)) => {
                        if row.values.len() != width {
                            return Err(format!(
                                "row {} has {} values, expected {width}",
                                row.row,
                                row.values.len()
                            ));
                        }
                        totals.observe(&row)?;
                        fit_snowflake_row(&mut row, &columns, &types)?;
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
        if !how.sum_columns.is_empty() {
            let actual = session
                .query_i64(&format!("SELECT COUNT(*) FROM {stage}"))
                .await
                .map_err(|e| e.to_string())?;
            if u64::try_from(actual).ok() != Some(count) {
                return Err(format!(
                    "staged row count differs: expected {count}, got {actual}; output withheld"
                ));
            }
            totals.verify(&mut session, &stage).await?;
        }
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
        if !how.replace_by.is_empty() {
            let (nulls, delete) = replace_by_sql(&target, &stage, &how.replace_by);
            // A NULL would match no row, so the old rows would stay.
            if session.query_i64(&nulls).await.map_err(|e| e.to_string())? > 0 {
                return Err("a replace-by column has NULL values; no rows were changed".into());
            }
            session.execute(&delete).await.map_err(|e| e.to_string())?;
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
        if !how.sum_columns.is_empty()
            && how.mode.is_none()
            && (how.truncate || !how.replace_by.is_empty())
        {
            let scope = if how.truncate {
                target.clone()
            } else {
                let on = how
                    .replace_by
                    .iter()
                    .map(|c| {
                        let c = quote_ident(c);
                        format!("t.{c} = s.{c}")
                    })
                    .collect::<Vec<_>>()
                    .join(" AND ");
                format!("{target} t WHERE EXISTS (SELECT 1 FROM {stage} s WHERE {on})")
            };
            let actual = session
                .query_i64(&format!("SELECT COUNT(*) FROM {scope}"))
                .await
                .map_err(|e| e.to_string())?;
            if u64::try_from(actual).ok() != Some(count) {
                return Err(format!(
                    "published row count differs: expected {count}, got {actual}; output withheld"
                ));
            }
            totals
                .verify(&mut session, &scope)
                .await
                .map_err(|e| format!("published total check: {e}"))?;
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

/// The NULL check and the delete of the rows `replace-by` replaces.
pub(super) fn replace_by_sql(target: &str, stage: &str, columns: &[String]) -> (String, String) {
    use hoppin_snowflake::replace::quote_ident;
    let quoted: Vec<String> = columns.iter().map(|c| quote_ident(c)).collect();
    let null = quoted
        .iter()
        .map(|c| format!("{c} IS NULL"))
        .collect::<Vec<_>>()
        .join(" OR ");
    let on = quoted
        .iter()
        .map(|c| format!("t.{c} = s.{c}"))
        .collect::<Vec<_>>()
        .join(" AND ");
    let names = quoted.join(", ");
    (
        format!("SELECT COUNT(*) FROM {stage} WHERE {null}"),
        format!("DELETE FROM {target} t USING (SELECT DISTINCT {names} FROM {stage}) s WHERE {on}"),
    )
}

/// Validate and build the duplicate check, missing-key check and MERGE.
pub(super) fn snowflake_merge_sql(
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
