//! Cursor positions and the batches the destination has committed.

use super::*;

/// Decode the cursor columns projected as text by the source query. SQLite
/// includes storage classes so numeric keys retain numeric ordering.
pub(super) fn cursor_mark(
    bookmark: Vec<Value>,
    columns: &[&String],
    dialect: Dialect,
    mysql_types: &[hoppin_db::ColumnDef],
) -> Result<Mark, String> {
    let mut bookmark = bookmark.into_iter();
    let mut parts = columns.iter().map(|column| {
        let Some(Value::Text(value)) = bookmark.next() else {
            return Err(format!("incremental cursor column `{column}` must have a non-NULL value"));
        };
        if value.contains('\0') {
            return Err(format!("incremental cursor column `{column}` contains a NUL byte"));
        }
        let kind = if dialect == Dialect::Sqlite {
            match bookmark.next() {
                Some(Value::Text(storage)) if storage == "text" => Kind::Text,
                Some(Value::Text(storage)) if storage == "integer" => Kind::Number,
                _ => return Err(format!("SQLite incremental cursor column `{column}` must contain an integer or text")),
            }
        } else if dialect == Dialect::MySql {
            mysql_types.iter()
                .find(|def| def.name.eq_ignore_ascii_case(column))
                .and_then(|def| mysql_cursor_kind(&def.declared))
                .ok_or_else(|| format!("unsupported MySQL incremental cursor column `{column}`"))?
        } else {
            Kind::Text
        };
        Ok(Saved { column: (*column).clone(), value: Some(value), kind })
    });
    let first = parts.next().ok_or("incremental cursor has no columns")??;
    let mark = Mark {
        column: first.column,
        kind: first.kind,
        value: first.value.ok_or("incremental cursor is NULL")?,
        key: parts.collect::<Result<_, _>>()?,
    };
    if bookmark.next().is_some() {
        return Err("source returned unexpected cursor columns".into());
    }
    validate_mark(&mark)?;
    Ok(mark)
}

pub(super) fn validate_mark(mark: &Mark) -> Result<(), String> {
    let valid = |kind, value: &str| match kind {
        Kind::Text => !value.contains('\0'),
        Kind::Number => value.parse::<i64>().is_ok(),
        _ => false,
    };
    if !valid(mark.kind, &mark.value)
        || mark
            .key
            .iter()
            .any(|key| key.value.as_deref().is_none_or(|v| !valid(key.kind, v)))
    {
        return Err("invalid incremental cursor".into());
    }
    Ok(())
}

#[cfg(feature = "fault-injection")]
pub(super) fn pause(variable: &str, sequence: u64) -> Result<(), String> {
    if let Some(target) = std::env::var_os("HOPPIN_TEST_INCREMENTAL_SEQUENCE") {
        let target = target
            .to_string_lossy()
            .parse::<u64>()
            .map_err(|_| "invalid fault injection sequence".to_string())?;
        if target != sequence {
            return Ok(());
        }
    }
    if let Some(path) = std::env::var_os(variable) {
        std::fs::write(path, b"ready").map_err(|error| error.to_string())?;
        if let Some(release) = std::env::var_os("HOPPIN_TEST_INCREMENTAL_RELEASE") {
            while !std::path::Path::new(&release).exists() {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        } else {
            loop {
                std::thread::park();
            }
        }
    }
    Ok(())
}

pub(super) fn latest(
    url: &str,
    prefix: &str,
    definition: &str,
    legacy_definition: Option<&str>,
) -> Result<(u64, Option<CommittedBatch>), String> {
    db_step::runtime()?.block_on(async {
        let mut db = db_step::connect(url).await?;
        let dialect = db.dialect();
        if !matches!(dialect, Dialect::Postgres | Dialect::Sqlite | Dialect::MySql) {
            return Err("unsupported destination for atomic incremental state".into());
        }
        db_step::recovery_ledger(&mut db).await?;
        let pattern = dialect.quote_str(&format!("{prefix}%"));
        let rows = db.query_text(&format!("SELECT marker, identity FROM hoppin_recovery_commits WHERE marker LIKE {pattern} ORDER BY marker DESC LIMIT 1"))
            .await.map_err(|e| e.to_string())?;
        let Some(row) = rows.first() else { return Ok((0, None)); };
        let [Some(marker), Some(identity)] = row.as_slice() else {
            return Err("invalid incremental ledger record".into());
        };
        let sequence = marker.strip_prefix(prefix).filter(|suffix| suffix.len() == 20)
            .and_then(|suffix| suffix.parse().ok()).filter(|seq| *seq > 0)
            .ok_or("invalid incremental batch sequence")?;
        let batch: CommittedBatch = serde_json::from_str(identity).map_err(|e| e.to_string())?;
        if batch.definition != definition
            && !(batch.window.is_none() && legacy_definition == Some(batch.definition.as_str()))
        {
            return Err("pipeline differs from the incremental job already committed to this destination".into());
        }
        validate_batch(&batch)?;
        Ok((sequence, Some(batch)))
    })
}

pub(super) fn validate_batch(batch: &CommittedBatch) -> Result<(), String> {
    validate_mark(&batch.mark)?;
    if let Some(window) = &batch.window {
        if window.version != 1 {
            return Err("unsupported incremental window version".into());
        }
        validate_mark(&window.upper)?;
        let same_columns = |mark: &Mark| {
            mark.column == batch.mark.column
                && mark.key.iter().map(|key| &key.column).eq(batch
                    .mark
                    .key
                    .iter()
                    .map(|key| &key.column))
        };
        if !same_columns(&window.upper) || (window.start_only && batch.mark != window.upper) {
            return Err("invalid incremental window bounds".into());
        }
        if let Some(previous) = &window.previous {
            validate_mark(previous)?;
            if !same_columns(previous) {
                return Err("invalid incremental window bounds".into());
            }
        }
    }
    Ok(())
}
