//! Destination-backed checkpoints for ordered database batches.

use hoppin_core::data::{Item, Value};
use hoppin_core::sql::{Dialect, MergeMode};

use crate::checkpoint::{Kind, Mark, Point, Saved, Settings};
use crate::db_step::{self, DbWriter, Write};
use crate::definition::{PipelineDef, Route, StepKind};
use crate::recovery::{connection_digest, step_digest};
use crate::runner::{self, RunOptions};
use crate::transform::Outcome;

#[derive(serde::Serialize, serde::Deserialize)]
struct CommittedBatch {
    definition: String,
    mark: Mark,
}

#[derive(Default, serde::Serialize)]
pub struct Report {
    pub batches: u64,
    pub rows: u64,
}

fn supported(url: &str) -> bool {
    ["sqlite:", "postgres:", "postgresql:", "mysql:"]
        .iter()
        .any(|prefix| url.starts_with(prefix))
}

fn mysql_cursor_kind(declared: &str) -> Option<Kind> {
    let lower = declared.trim().to_ascii_lowercase();
    let base = lower.split(['(', ' ']).next()?;
    match base {
        "tinyint" | "smallint" | "mediumint" | "int" | "integer" | "bigint" => Some(Kind::Number),
        "char" | "varchar" | "tinytext" | "text" | "mediumtext" | "longtext" | "date"
        | "datetime" | "timestamp" => Some(Kind::Text),
        _ => None,
    }
}

/// Read an ordered source table in bounded pages. The destination owns the
/// checkpoint; the ordinary sidecar checkpoint remains a separate mode.
pub fn run(
    def: &PipelineDef,
    options: &RunOptions,
    name: &str,
    batch_size: usize,
) -> Result<Report, String> {
    if name.trim().is_empty() || !(1..=100_000).contains(&batch_size) {
        return Err("incremental job needs a name and a batch size from 1 to 100000".into());
    }
    let steps = runner::resolve_replay_steps(def, options)?;
    let links = def.links();
    if steps.len() < 2
        || links.len() + 1 != steps.len()
        || !steps.windows(2).all(|pair| {
            links.iter().any(|link| {
                link.from == pair[0].name && link.to == pair[1].name && link.when == Route::Rows
            })
        })
    {
        return Err("atomic incremental runs require a single linear rows path".into());
    }
    let StepKind::DbInput {
        url: input_url,
        query: None,
        table: Some(input_table),
        incremental: Some(column),
        incremental_key,
        lookback: None,
        nulls_every_run: false,
    } = &steps[0].kind
    else {
        return Err("atomic incremental runs require a db-input table with incremental set, without lookback or incremental-nulls".into());
    };
    let StepKind::DbOutput {
        url: output_url,
        table: output_table,
        mode,
        keys,
        update,
        truncate: false,
        min_rows: 0,
        work_table: None,
        stage: None,
        stage_url: None,
    } = &steps.last().expect("checked path").kind
    else {
        return Err(
            "atomic incremental runs require a db-output without truncate or staging".into(),
        );
    };
    if !supported(input_url) || !supported(output_url) {
        return Err(
            "atomic incremental runs require PostgreSQL, SQLite or MySQL at both ends".into(),
        );
    }
    if input_url == output_url && input_table.eq_ignore_ascii_case(output_table) {
        return Err("atomic incremental runs require distinct source and output tables".into());
    }
    if output_table
        .rsplit('.')
        .next()
        .is_some_and(|table| table.eq_ignore_ascii_case("hoppin_recovery_commits"))
    {
        return Err("the recovery ledger cannot be an output table".into());
    }
    let write = Write {
        mode: mode.map(|mode| match mode {
            crate::definition::MergeMode::Upsert => MergeMode::Upsert,
            crate::definition::MergeMode::Update => MergeMode::Update,
            crate::definition::MergeMode::Delete => MergeMode::Delete,
            crate::definition::MergeMode::InsertNew => MergeMode::InsertNew,
        }),
        keys: keys.clone(),
        update: update.clone(),
        ..Write::default()
    };
    let mut transforms = Vec::new();
    for step in &steps[1..steps.len() - 1] {
        if !matches!(
            step.kind,
            StepKind::Select { .. }
                | StepKind::Remove { .. }
                | StepKind::Rename { .. }
                | StepKind::Cast { .. }
                | StepKind::Validate { .. }
                | StepKind::Map { .. }
                | StepKind::IfNull { .. }
                | StepKind::Pass
        ) {
            return Err(format!(
                "step `{}` is not a supported row-local incremental step",
                step.name
            ));
        }
        if let Some(transform) = runner::transform(step)? {
            transforms.push(transform);
        }
    }
    let runtime = db_step::runtime()?;
    let (dialect, pk, mysql_types) = runtime.block_on(async {
        let mut input = db_step::connect(input_url).await?;
        let pk = input
            .primary_key(input_table)
            .await
            .map_err(|e| e.to_string())?;
        let types = if input.dialect() == Dialect::MySql {
            input
                .column_defs(input_table)
                .await
                .map_err(|e| e.to_string())?
        } else {
            Vec::new()
        };
        Ok::<_, String>((input.dialect(), pk, types))
    })?;
    let keys = if incremental_key.is_empty() {
        pk.clone()
    } else {
        incremental_key.clone()
    };
    if pk.is_empty() || !pk.iter().all(|part| keys.contains(part)) {
        return Err("incremental-key must include the source table's full primary key".into());
    }
    if dialect == Dialect::MySql {
        for cursor in std::iter::once(column).chain(&keys) {
            let kind = mysql_types
                .iter()
                .find(|def| def.name.eq_ignore_ascii_case(cursor))
                .and_then(|def| mysql_cursor_kind(&def.declared));
            if kind.is_none() {
                return Err(format!(
                    "unsupported MySQL incremental cursor column `{cursor}`"
                ));
            }
        }
    }
    let settings = Settings {
        column: column.clone(),
        key: keys,
        ..Settings::default()
    };
    let definition = steps
        .iter()
        .map(|step| {
            step_digest(step)
                .ok_or_else(|| format!("step `{}` cannot be serialized losslessly", step.name))
        })
        .collect::<Result<Vec<_>, _>>()?
        .join(":");
    let prefix = format!("incremental:{}:", connection_digest(name));
    let (mut sequence, mut since) = latest(output_url, &prefix, &definition)?;
    if let Some(mark) = &since
        && (mark.column != settings.column
            || !mark.key.iter().map(|part| &part.column).eq(&settings.key))
    {
        return Err("saved incremental cursor columns differ from the source order".into());
    }
    if sequence == 0
        && options
            .state_file
            .as_ref()
            .is_some_and(|path| path.exists())
    {
        return Err("ordinary incremental checkpoint exists; use a fresh target and pipeline state for the atomic job".into());
    }
    let mut report = Report::default();
    loop {
        let point = Point::new(&steps[0].name, settings.clone(), since);
        let source_column = |name: &str| format!("hoppin_input.{}", dialect.quote_ident(name));
        let condition = point.condition(
            source_column,
            |value, _| dialect.quote_str(value),
            str::to_owned,
        )?;
        let sorting = std::iter::once(column)
            .chain(&settings.key)
            .map(|name| {
                let column = source_column(name);
                if dialect == Dialect::MySql {
                    format!("{column} ASC")
                } else {
                    format!("{column} ASC NULLS FIRST")
                }
            })
            .collect::<Vec<_>>()
            .join(", ");
        let filter = condition.map_or(String::new(), |sql| format!(" WHERE {sql}"));
        let cursor_columns: Vec<_> = std::iter::once(column).chain(&settings.key).collect();
        let projection = cursor_columns
            .iter()
            .map(|name| {
                let ident = source_column(name);
                match dialect {
                    Dialect::Sqlite => format!("CAST({ident} AS TEXT), typeof({ident})"),
                    Dialect::MySql => format!("CAST({ident} AS CHAR)"),
                    _ => format!("CAST({ident} AS TEXT)"),
                }
            })
            .collect::<Vec<_>>()
            .join(", ");
        let query = format!(
            "SELECT *, {projection} FROM {} AS hoppin_input{filter} ORDER BY {sorting} LIMIT {batch_size}",
            dialect.quote_name(input_table)
        );
        let mut source = db_step::open_source(input_url, Some(&query), None, None)?;
        let cursor_width = cursor_columns.len() * if dialect == Dialect::Sqlite { 2 } else { 1 };
        let mut schema = source.schema().clone();
        let width = schema
            .fields
            .len()
            .checked_sub(cursor_width)
            .ok_or("source omitted cursor columns")?;
        schema.fields.truncate(width);
        for transform in &mut transforms {
            schema = transform
                .output_schema(&schema)
                .map_err(|error| error.to_string())?;
        }
        let mut rows = Vec::new();
        let mut position = None;
        while let Some(item) = source.next_item().map_err(|e| e.to_string())? {
            let Item::Row(mut row) = item else {
                return Err("source rejected a row before the checkpoint".into());
            };
            let mut bookmark = row.values.split_off(width).into_iter();
            let mut parts = cursor_columns.iter().map(|column| {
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
            let first = parts.next().expect("incremental column")?;
            let mark = Mark {
                column: first.column,
                kind: first.kind,
                value: first.value.expect("non-null value"),
                key: parts.collect::<Result<_, _>>()?,
            };
            validate_mark(&mark)?;
            if position.as_ref().or(point.since.as_ref()) == Some(&mark) {
                return Err("source cursor did not advance".into());
            }
            position = Some(mark);
            for transform in &mut transforms {
                row = match transform.apply(row).map_err(|e| e.to_string())? {
                    Outcome::Keep(row) => row,
                    Outcome::Reject { reason, .. } => {
                        return Err(format!(
                            "incremental batch contains a rejected row: {reason}"
                        ));
                    }
                    _ => return Err("incremental transform must produce one row".into()),
                };
            }
            rows.push(row);
        }
        drop(source);
        let Some(mark) = position else {
            return Ok(report);
        };
        sequence = sequence
            .checked_add(1)
            .ok_or("incremental batch number exhausted")?;
        let identity = serde_json::to_string(&CommittedBatch {
            definition: definition.clone(),
            mark: mark.clone(),
        })
        .map_err(|e| e.to_string())?;
        let marker = format!("{prefix}{sequence:020}");
        let mut writer = DbWriter::start_with_identity(
            output_url,
            output_table,
            write.clone(),
            &steps[0].name,
            Some((marker, identity)),
        );
        if writer.begin(&schema).is_err() {
            return Err(writer.failure());
        }
        for row in rows {
            if writer.write(row).is_err() {
                return Err(writer.failure());
            }
        }
        #[cfg(feature = "fault-injection")]
        if writer.prepare().is_err() {
            return Err(writer.failure());
        }
        #[cfg(feature = "fault-injection")]
        pause("HOPPIN_TEST_INCREMENTAL_PREPARED", sequence)?;
        report.rows += writer.commit()?;
        #[cfg(feature = "fault-injection")]
        pause("HOPPIN_TEST_INCREMENTAL_COMMITTED", sequence)?;
        report.batches += 1;
        since = Some(mark);
    }
}

fn validate_mark(mark: &Mark) -> Result<(), String> {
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
fn pause(variable: &str, sequence: u64) -> Result<(), String> {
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
        loop {
            std::thread::park();
        }
    }
    Ok(())
}

fn latest(url: &str, prefix: &str, definition: &str) -> Result<(u64, Option<Mark>), String> {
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
        if batch.definition != definition {
            return Err("pipeline differs from the incremental job already committed to this destination".into());
        }
        validate_mark(&batch.mark)?;
        Ok((sequence, Some(batch.mark)))
    })
}

#[cfg(test)]
mod mysql_cursor_tests {
    use super::{Kind, mysql_cursor_kind};

    #[test]
    fn only_losslessly_representable_cursor_types_are_allowed() {
        for name in ["bigint unsigned", "int", "tinyint(1)"] {
            assert_eq!(mysql_cursor_kind(name), Some(Kind::Number), "{name}");
        }
        for name in ["varchar(64)", "TEXT", "datetime(6)", "timestamp"] {
            assert_eq!(mysql_cursor_kind(name), Some(Kind::Text), "{name}");
        }
        for name in [
            "decimal(30,4)",
            "double",
            "varbinary(64)",
            "blob",
            "json",
            "enum('a','b')",
            "",
        ] {
            assert_eq!(mysql_cursor_kind(name), None, "{name}");
        }
    }
}
