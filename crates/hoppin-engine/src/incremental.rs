//! Destination-backed checkpoints for ordered database batches.

use hoppin_core::data::{DataError, Item, Location, RecordSource, Row, Schema, Value};
use hoppin_core::sql::{Dialect, MergeMode};
use std::path::{Path, PathBuf};

use crate::checkpoint::{Kind, Lookback, Mark, Point, Saved, Settings};
use crate::db_step::{self, DbWriter, Write};
use crate::definition::{PipelineDef, Route, StepKind};
use crate::recovery::{connection_digest, step_digest};
use crate::runner::{self, RunOptions};
use crate::transform::Outcome;

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
struct CommittedBatch {
    definition: String,
    mark: Mark,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    window: Option<CommittedWindow>,
}

/// A page committed inside a bounded lookback window. The previous watermark
/// remains unchanged until the window completes. `mark` in the containing
/// record is the last committed page position, not the watermark.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
struct CommittedWindow {
    version: u8,
    previous: Option<Mark>,
    upper: Mark,
    #[serde(default)]
    start_only: bool,
}

#[derive(Default, serde::Serialize)]
pub struct Report {
    pub batches: u64,
    pub rows: u64,
    pub missing: u64,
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
    run_inner(def, options, name, batch_size, None)
}

/// Explicit full or half-open timestamp-range reconciliation. Missing output
/// keys are published to a new CSV file and are never removed from the target.
#[derive(Debug, Clone)]
pub struct ReconcileRequest {
    pub from: Option<String>,
    pub until: Option<String>,
    pub missing_keys: PathBuf,
}

pub fn reconcile(
    def: &PipelineDef,
    options: &RunOptions,
    name: &str,
    request: &ReconcileRequest,
) -> Result<Report, String> {
    run_inner(def, options, name, 10_000, Some(request))
}

fn run_inner(
    def: &PipelineDef,
    options: &RunOptions,
    name: &str,
    batch_size: usize,
    reconcile: Option<&ReconcileRequest>,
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
        lookback,
        nulls_every_run: false,
    } = &steps[0].kind
    else {
        return Err("atomic incremental runs require a db-input table with incremental set, without incremental-nulls".into());
    };
    let lookback = lookback.as_deref().map(Lookback::parse).transpose()?;
    if reconcile.is_some() && lookback.is_none() {
        return Err("reconciliation requires an atomic lookback upsert definition".into());
    }
    if matches!(lookback, Some(Lookback::Number(_))) {
        return Err("atomic lookback requires a timestamp duration".into());
    }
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
    if lookback.is_some() && *mode != Some(MergeMode::Upsert) {
        return Err("atomic lookback requires upsert output".into());
    }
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
        skip_unchanged: lookback.is_some(),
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
        let types = if input.dialect() == Dialect::MySql || lookback.is_some() {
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
    let mut timestamp_precisions: Vec<(String, u32)> = Vec::new();
    let mut timezone_columns: Vec<String> = Vec::new();
    let mut text_lengths: Vec<(String, u32)> = Vec::new();
    let mut case_insensitive_output = false;
    let mut text_primary_keys: Vec<String> = Vec::new();
    if lookback.is_some() {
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
                let (schema, table) = output_table.rsplit_once('.').map_or((None, output_table.as_str()), |(schema, table)| (Some(schema), table));
                let default_schema = if output_dialect == Dialect::Postgres { "current_schema()" } else { "DATABASE()" };
                let schema = schema.map_or(default_schema.to_string(), |schema| output_dialect.quote_str(schema));
                let cast = if output_dialect == Dialect::Postgres { "TEXT" } else { "CHAR" };
                let query = format!("SELECT column_name, CAST(datetime_precision AS {cast}) FROM information_schema.columns WHERE table_schema = {schema} AND table_name = {}", output_dialect.quote_str(table));
                output.query_text(&query).await.map_err(|e| e.to_string())?
            } else { Vec::new() };
            Ok::<_, String>((keys, types, output_dialect, precision_rows))
        })?;
        case_insensitive_output = output_dialect != Dialect::Postgres;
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
            if field.ty != hoppin_core::sql::ColumnType::Timestamp {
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
        if !same(&pk, output_keys) {
            return Err(
                "atomic lookback requires output keys matching the source primary key".into(),
            );
        }
        // A text key is safe only when the target's primary index cannot
        // collapse distinct values. The merge itself uses binary key equality.
        for key in &pk {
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
            return Err("atomic lookback requires a matching full unique index with safe types or collations".into());
        }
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
    let definition_of = |steps: &[crate::definition::StepDef]| {
        steps
            .iter()
            .map(|step| {
                step_digest(step)
                    .ok_or_else(|| format!("step `{}` cannot be serialized losslessly", step.name))
            })
            .collect::<Result<Vec<_>, _>>()
            .map(|digests| digests.join(":"))
    };
    let definition = definition_of(&steps)?;
    // An existing atomic upsert may opt into lookback without discarding its
    // destination watermark. Only the removal of this one setting is allowed.
    let legacy_definition = if lookback.is_some() {
        let mut legacy = steps.clone();
        if let StepKind::DbInput { lookback, .. } = &mut legacy[0].kind {
            *lookback = None;
        }
        Some(definition_of(&legacy)?)
    } else {
        None
    };
    let prefix = format!("incremental:{}:", connection_digest(name));
    let (mut sequence, last) = latest(
        output_url,
        &prefix,
        &definition,
        legacy_definition.as_deref(),
    )?;
    if lookback.is_none() && last.as_ref().is_some_and(|batch| batch.window.is_some()) {
        return Err("unfinished lookback window is not supported by this version".into());
    }
    let mut since = last.as_ref().and_then(|batch| {
        if batch
            .window
            .as_ref()
            .is_some_and(|window| window.start_only)
        {
            None
        } else {
            Some(batch.mark.clone())
        }
    });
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
    let source_column = |name: &str| format!("hoppin_input.{}", dialect.quote_ident(name));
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
    let cursor_width = cursor_columns.len() * if dialect == Dialect::Sqlite { 2 } else { 1 };
    let sorting = cursor_columns
        .iter()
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
    let mut start_pending = lookback.is_some()
        && last
            .as_ref()
            .and_then(|batch| batch.window.as_ref())
            .is_none();
    let window = if lookback.is_some() {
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
                        return Err(
                            "atomic lookback requires canonical SQLite TEXT timestamps".into()
                        );
                    }
                }
            }
        }
        if let Some(request) = reconcile {
            let previous = last
                .as_ref()
                .ok_or("reconciliation requires a completed atomic incremental run")?;
            if previous.window.is_some() {
                return Err("complete the active lookback window before reconciliation".into());
            }
            return reconcile_rows(ReconcileContext {
                request,
                input_url,
                input_table,
                output_url,
                output_table,
                source_name: &steps[0].name,
                column,
                pk: &pk,
                text_keys: &text_primary_keys,
                output_dialect: if case_insensitive_output {
                    None
                } else {
                    Some(Dialect::Postgres)
                },
                timestamp_precisions: &timestamp_precisions,
                timezone_columns: &timezone_columns,
                text_lengths: &text_lengths,
                write,
                sequence,
                prefix: &prefix,
                previous,
                transforms: &mut transforms,
            });
        }
        if let Some(active) = last.as_ref().and_then(|batch| batch.window.clone()) {
            if active.previous.as_ref().is_some_and(|m| {
                m.column != settings.column || !m.key.iter().map(|k| &k.column).eq(&settings.key)
            }) || active.upper.column != settings.column
                || !active.upper.key.iter().map(|k| &k.column).eq(&settings.key)
            {
                return Err("saved lookback window columns differ from the source order".into());
            }
            Some(active)
        } else {
            // Choose U in the database's own tuple order. Retain H when no
            // current source row sorts after it, even if H was deleted.
            let previous = since.take();
            let previous_point = Point::new(&steps[0].name, settings.clone(), previous.clone());
            let after = previous_point.condition(
                source_column,
                |v, _| dialect.quote_str(v),
                str::to_owned,
            )?;
            let where_after = after.map_or(String::new(), |value| format!(" WHERE {value}"));
            let descending = cursor_columns
                .iter()
                .map(|name| format!("{} DESC", source_column(name)))
                .collect::<Vec<_>>()
                .join(", ");
            let query = format!(
                "SELECT *, {projection} FROM {} AS hoppin_input{where_after} ORDER BY {descending} LIMIT 1",
                dialect.quote_name(input_table)
            );
            let mut source = db_step::open_source(input_url, Some(&query), None, None)?;
            let candidate = match source.next_item().map_err(|e| e.to_string())? {
                Some(Item::Row(mut row)) => {
                    let width = row
                        .values
                        .len()
                        .checked_sub(cursor_width)
                        .ok_or("source omitted cursor columns")?;
                    Some(cursor_mark(
                        row.values.split_off(width),
                        &cursor_columns,
                        dialect,
                        &mysql_types,
                    )?)
                }
                Some(_) => return Err("source rejected a row before the checkpoint".into()),
                None => None,
            };
            drop(source);
            let Some(upper) = candidate.or_else(|| previous.clone()) else {
                return Ok(report);
            };
            if hoppin_core::date::parse_timestamp(&upper.value).is_none() {
                return Err("atomic lookback requires parseable timestamp values".into());
            }
            Some(CommittedWindow {
                version: 1,
                previous,
                upper,
                start_only: true,
            })
        }
    } else {
        None
    };
    loop {
        let point = Point::new(&steps[0].name, settings.clone(), since);
        let mut predicates = Vec::new();
        if let Some(condition) = point.condition(
            source_column,
            |value, _| dialect.quote_str(value),
            str::to_owned,
        )? {
            predicates.push(condition);
        }
        if let Some(active) = &window {
            let mut lower_settings = settings.clone();
            lower_settings.lookback = lookback.clone();
            let lower = Point::new(&steps[0].name, lower_settings, active.previous.clone());
            if let Some(condition) = lower.condition(
                source_column,
                |value, _| dialect.quote_str(value),
                str::to_owned,
            )? {
                predicates.push(condition);
            }
            let upper = Point::new(&steps[0].name, settings.clone(), Some(active.upper.clone()));
            let condition = upper
                .condition(
                    source_column,
                    |value, _| dialect.quote_str(value),
                    str::to_owned,
                )?
                .ok_or("lookback upper bound missing")?;
            predicates.push(format!("NOT ({condition})"));
        }
        let filter = if predicates.is_empty() {
            String::new()
        } else {
            format!(" WHERE {}", predicates.join(" AND "))
        };
        let query = format!(
            "SELECT *, {projection} FROM {} AS hoppin_input{filter} ORDER BY {sorting} LIMIT {batch_size}",
            dialect.quote_name(input_table)
        );
        let mut source = db_step::open_source(input_url, Some(&query), None, None)?;
        let mut schema = source.schema().clone();
        let width = schema
            .fields
            .len()
            .checked_sub(cursor_width)
            .ok_or("source omitted cursor columns")?;
        schema.fields.truncate(width);
        let input_schema = schema.clone();
        for transform in &mut transforms {
            schema = transform
                .output_schema(&schema)
                .map_err(|error| error.to_string())?;
        }
        let key_positions = if window.is_some() {
            pk.iter()
                .map(|key| {
                    let input = input_schema
                        .index_of(key)
                        .ok_or_else(|| format!("source primary key `{key}` is missing"))?;
                    let output = schema
                        .index_of(key)
                        .ok_or_else(|| format!("transform removed primary key `{key}`"))?;
                    Ok((input, output))
                })
                .collect::<Result<Vec<_>, String>>()?
        } else {
            Vec::new()
        };
        let output_index = |name: &str| {
            schema.fields.iter().position(|field| {
                field.name == name
                    || (case_insensitive_output && field.name.eq_ignore_ascii_case(name))
            })
        };
        if let Some(name) = timezone_columns
            .iter()
            .find(|name| output_index(name).is_some())
        {
            return Err(format!(
                "atomic lookback requires a timezone-independent output timestamp column `{name}`"
            ));
        }
        let length_positions = text_lengths
            .iter()
            .filter_map(|(name, length)| output_index(name).map(|index| (index, name, *length)))
            .collect::<Vec<_>>();
        let timestamp_positions = timestamp_precisions
            .iter()
            .filter_map(|(name, precision)| {
                output_index(name).map(|index| (index, name, *precision))
            })
            .collect::<Vec<_>>();
        if start_pending {
            // Persist H and U before the first page. This marker commits no
            // output rows, but reserves the sequence and fixes the window if
            // the process stops before a later page can commit.
            drop(source);
            let active = window.as_ref().ok_or("lookback window missing")?;
            sequence = sequence
                .checked_add(1)
                .ok_or("incremental batch number exhausted")?;
            let identity = serde_json::to_string(&CommittedBatch {
                definition: definition.clone(),
                mark: active.upper.clone(),
                window: Some(active.clone()),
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
            #[cfg(feature = "fault-injection")]
            if writer.prepare().is_err() {
                return Err(writer.failure());
            }
            #[cfg(feature = "fault-injection")]
            pause("HOPPIN_TEST_INCREMENTAL_PREPARED", sequence)?;
            writer.commit()?;
            #[cfg(feature = "fault-injection")]
            pause("HOPPIN_TEST_INCREMENTAL_COMMITTED", sequence)?;
            start_pending = false;
            since = None;
            continue;
        }
        let mut rows = Vec::new();
        let mut position = None;
        while let Some(item) = source.next_item().map_err(|e| e.to_string())? {
            let Item::Row(mut row) = item else {
                return Err("source rejected a row before the checkpoint".into());
            };
            let bookmark = row.values.split_off(width);
            let mark = cursor_mark(bookmark, &cursor_columns, dialect, &mysql_types)?;
            if window.is_some() && hoppin_core::date::parse_timestamp(&mark.value).is_none() {
                return Err("atomic lookback requires parseable timestamp values".into());
            }
            if position.as_ref().or(point.since.as_ref()) == Some(&mark) {
                return Err("source cursor did not advance".into());
            }
            position = Some(mark);
            row = transform_checked_row(
                row,
                &mut transforms,
                &key_positions,
                &length_positions,
                &timestamp_positions,
            )?;
            rows.push(row);
        }
        drop(source);
        let complete = window.is_some() && rows.len() < batch_size;
        let mark = match (position, &window, complete) {
            (Some(_), Some(active), true) => active.upper.clone(),
            (None, Some(active), true) => active.upper.clone(),
            (Some(mark), _, _) => mark,
            (None, _, _) => return Ok(report),
        };
        let saved_window = if complete {
            None
        } else {
            window.clone().map(|mut active| {
                active.start_only = false;
                active
            })
        };
        sequence = sequence
            .checked_add(1)
            .ok_or("incremental batch number exhausted")?;
        let identity = serde_json::to_string(&CommittedBatch {
            definition: definition.clone(),
            mark: mark.clone(),
            window: saved_window,
        })
        .map_err(|e| e.to_string())?;
        let marker = format!("{prefix}{sequence:020}");
        // A competing writer can finish this window after the source page was
        // read but before this transaction begins. The marker must still fence
        // out this stale snapshot before any output becomes visible.
        #[cfg(feature = "fault-injection")]
        pause("HOPPIN_TEST_INCREMENTAL_BEFORE_WRITE", sequence)?;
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
        if complete {
            return Ok(report);
        }
        since = Some(mark);
    }
}

/// Apply the row-local path and check that output keys and constrained values
/// are preserved. Reconciliation must use exactly the same rules as incremental
/// batches before comparing or writing a transformed snapshot.
fn transform_checked_row(
    mut row: Row,
    transforms: &mut [Box<dyn crate::Transform + Send>],
    key_positions: &[(usize, usize)],
    length_positions: &[(usize, &String, u32)],
    timestamp_positions: &[(usize, &String, u32)],
) -> Result<Row, String> {
    let original_keys: Vec<_> = key_positions
        .iter()
        .map(|(input, _)| row.values[*input].clone())
        .collect();
    for transform in transforms.iter_mut() {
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
    if key_positions
        .iter()
        .zip(&original_keys)
        .any(|((_, output), original)| row.values.get(*output) != Some(original))
    {
        return Err(
            "atomic incremental transforms must preserve checked key and timestamp values".into(),
        );
    }
    for (index, name, length) in length_positions {
        let Some(value) = row.values.get(*index) else {
            return Err(format!("output column `{name}` is missing"));
        };
        if !value.is_null() && value.to_string().chars().count() > *length as usize {
            return Err(format!(
                "output column `{name}` would exceed its text length"
            ));
        }
    }
    for (index, name, precision) in timestamp_positions {
        let Some(value) = row.values.get(*index) else {
            return Err(format!("output timestamp `{name}` is missing"));
        };
        if value.is_null() {
            continue;
        }
        let converted =
            hoppin_core::sql::coerce(hoppin_core::sql::ColumnType::Timestamp, &value.to_string())?;
        let Value::Timestamp(timestamp) = converted else {
            return Err(format!("invalid output timestamp `{name}`"));
        };
        if timestamp.nanos % 10_u32.pow(9 - precision) != 0 {
            return Err(format!(
                "output timestamp `{name}` would lose fractional precision"
            ));
        }
    }
    Ok(row)
}

struct ReconcileContext<'a> {
    request: &'a ReconcileRequest,
    input_url: &'a str,
    input_table: &'a str,
    output_url: &'a str,
    output_table: &'a str,
    source_name: &'a str,
    column: &'a str,
    pk: &'a [String],
    text_keys: &'a [String],
    output_dialect: Option<Dialect>,
    timestamp_precisions: &'a [(String, u32)],
    timezone_columns: &'a [String],
    text_lengths: &'a [(String, u32)],
    write: Write,
    sequence: u64,
    prefix: &'a str,
    previous: &'a CommittedBatch,
    transforms: &'a mut [Box<dyn crate::Transform + Send>],
}

struct ReconcileSource<'a> {
    source: Box<dyn RecordSource>,
    schema: Schema,
    transforms: &'a mut [Box<dyn crate::Transform + Send>],
    key_positions: Vec<(usize, usize)>,
    expected_text: Vec<bool>,
    stamp_index: usize,
    sqlite_input: bool,
    from: Option<hoppin_core::date::Timestamp>,
    until: Option<hoppin_core::date::Timestamp>,
    lengths: Vec<(usize, &'a String, u32)>,
    precisions: Vec<(usize, &'a String, u32)>,
    keys: &'a mut crate::reconcile_snapshot::KeyIndex,
}

fn timestamp_value(value: &Value, sqlite: bool) -> Result<hoppin_core::date::Timestamp, String> {
    match value {
        Value::Timestamp(value) => Ok(*value),
        Value::Text(value) if !sqlite || sqlite_timestamp(value) => {
            hoppin_core::date::parse_timestamp(value)
                .ok_or_else(|| "invalid reconciliation timestamp".into())
        }
        _ => Err("reconciliation requires non-NULL canonical timestamps".into()),
    }
}

fn in_range(
    value: hoppin_core::date::Timestamp,
    from: Option<hoppin_core::date::Timestamp>,
    until: Option<hoppin_core::date::Timestamp>,
) -> bool {
    from.is_none_or(|from| value >= from) && until.is_none_or(|until| value < until)
}

impl RecordSource for ReconcileSource<'_> {
    fn schema(&self) -> &Schema {
        &self.schema
    }
    fn name(&self) -> String {
        self.source.name()
    }
    fn next_item(&mut self) -> Result<Option<Item>, DataError> {
        loop {
            let Some(item) = self.source.next_item()? else {
                return Ok(None);
            };
            let Item::Row(row) = item else {
                return Ok(Some(item));
            };
            let checked = || -> Result<(Row, bool, Vec<Value>), String> {
                let stamp = row
                    .values
                    .get(self.stamp_index)
                    .ok_or("missing reconciliation timestamp")?;
                let stamp = timestamp_value(stamp, self.sqlite_input)?;
                let mut keys = Vec::with_capacity(self.key_positions.len());
                for ((input, _), text) in self.key_positions.iter().zip(&self.expected_text) {
                    let value = row.values.get(*input).ok_or("missing reconciliation key")?;
                    if !matches!(
                        (text, value),
                        (true, Value::Text(_)) | (false, Value::Int(_))
                    ) {
                        return Err("reconciliation key has incompatible storage type".into());
                    }
                    keys.push(value.clone());
                }
                let row = transform_checked_row(
                    row,
                    self.transforms,
                    &self.key_positions,
                    &self.lengths,
                    &self.precisions,
                )?;
                Ok((row, in_range(stamp, self.from, self.until), keys))
            };
            let (row, selected, keys) =
                checked().map_err(|e| DataError::new(Location::default(), e))?;
            self.keys
                .source_key(&keys)
                .map_err(|e| DataError::new(Location::default(), e))?;
            if selected {
                return Ok(Some(Item::Row(row)));
            }
        }
    }
}

fn reconcile_rows(context: ReconcileContext<'_>) -> Result<Report, String> {
    let parse_bound =
        |value: &Option<String>| -> Result<Option<hoppin_core::date::Timestamp>, String> {
            value
                .as_ref()
                .map(|v| {
                    if !sqlite_timestamp(v) {
                        return Err("reconciliation bounds must be canonical timestamps".into());
                    }
                    hoppin_core::date::parse_timestamp(v)
                        .ok_or_else(|| "invalid reconciliation bound".into())
                })
                .transpose()
        };
    let from = parse_bound(&context.request.from)?;
    let until = parse_bound(&context.request.until)?;
    if matches!((from, until), (Some(a), Some(b)) if a >= b) {
        return Err("reconciliation requires from < until".into());
    }
    let path = &context.request.missing_keys;
    match std::fs::symlink_metadata(path) {
        Ok(_) => return Err("missing-key report already exists".into()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(format!("cannot inspect missing-key report: {error}")),
    }
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut report_file = tempfile::NamedTempFile::new_in(parent)
        .map_err(|e| format!("cannot create missing-key report: {e}"))?;
    let mut keys = crate::reconcile_snapshot::KeyIndex::create(&std::env::temp_dir())?;
    let source = db_step::open_source(context.input_url, None, Some(context.input_table), None)?;
    let input_schema = source.schema().clone();
    let mut schema = input_schema.clone();
    for transform in context.transforms.iter_mut() {
        schema = transform
            .output_schema(&schema)
            .map_err(|e| e.to_string())?;
    }
    let output_index = |name: &str| {
        schema.fields.iter().position(|field| {
            field.name == name
                || (context.output_dialect.is_none() && field.name.eq_ignore_ascii_case(name))
        })
    };
    let mut key_positions = context
        .pk
        .iter()
        .map(|key| {
            Ok((
                input_schema
                    .index_of(key)
                    .ok_or_else(|| format!("source key `{key}` is missing"))?,
                output_index(key).ok_or_else(|| format!("output key `{key}` is missing"))?,
            ))
        })
        .collect::<Result<Vec<_>, String>>()?;
    let stamp_index = input_schema
        .index_of(context.column)
        .ok_or("source timestamp is missing")?;
    let output_stamp = output_index(context.column)
        .ok_or("reconciliation requires the output timestamp column")?;
    if !key_positions.contains(&(stamp_index, output_stamp)) {
        key_positions.push((stamp_index, output_stamp));
    }
    if let Some(name) = context
        .timezone_columns
        .iter()
        .find(|name| output_index(name).is_some())
    {
        return Err(format!(
            "reconciliation requires timezone-independent output timestamp `{name}`"
        ));
    }
    let lengths = context
        .text_lengths
        .iter()
        .filter_map(|(name, length)| output_index(name).map(|i| (i, name, *length)))
        .collect();
    let precisions = context
        .timestamp_precisions
        .iter()
        .filter_map(|(name, precision)| output_index(name).map(|i| (i, name, *precision)))
        .collect();
    let expected_text = context
        .pk
        .iter()
        .map(|key| context.text_keys.iter().any(|text| text == key))
        .collect();
    let mut source = ReconcileSource {
        source,
        schema: schema.clone(),
        transforms: context.transforms,
        key_positions,
        expected_text,
        stamp_index,
        sqlite_input: context.input_url.starts_with("sqlite:"),
        from,
        until,
        lengths,
        precisions,
        keys: &mut keys,
    };
    let snapshot =
        crate::reconcile_snapshot::Snapshot::capture(&mut source, &std::env::temp_dir())?;
    drop(source);
    keys.begin_target()?;
    let mut target =
        db_step::open_source(context.output_url, None, Some(context.output_table), None)?;
    let target_schema = target.schema().clone();
    let target_index = |name: &str| {
        target_schema.fields.iter().position(|field| {
            field.name == name
                || (context.output_dialect.is_none() && field.name.eq_ignore_ascii_case(name))
        })
    };
    let target_keys = context
        .pk
        .iter()
        .map(|name| target_index(name).ok_or_else(|| format!("target key `{name}` is missing")))
        .collect::<Result<Vec<_>, _>>()?;
    let target_stamp = target_index(context.column).ok_or("target timestamp column missing")?;
    let mut missing = 0u64;
    {
        let mut csv = csv::Writer::from_writer(report_file.as_file_mut());
        csv.write_record(context.pk).map_err(|e| e.to_string())?;
        while let Some(item) = target.next_item().map_err(|e| e.to_string())? {
            let Item::Row(row) = item else {
                return Err("target rejected a row during reconciliation".into());
            };
            let stamp = row
                .values
                .get(target_stamp)
                .ok_or("missing target timestamp")?;
            let stamp = timestamp_value(stamp, context.output_url.starts_with("sqlite:"))?;
            if !in_range(stamp, from, until) {
                continue;
            }
            let key = target_keys
                .iter()
                .map(|&i| {
                    row.values
                        .get(i)
                        .cloned()
                        .ok_or("missing target key".to_string())
                })
                .collect::<Result<Vec<_>, _>>()?;
            for (value, name) in key.iter().zip(context.pk) {
                let text = context.text_keys.iter().any(|text| text == name);
                if !matches!(
                    (text, value),
                    (true, Value::Text(_)) | (false, Value::Int(_))
                ) {
                    return Err("target reconciliation key has incompatible storage type".into());
                }
            }
            if keys.target_missing(&key)? {
                missing = missing.checked_add(1).ok_or("too many missing keys")?;
                csv.write_record(key.iter().map(ToString::to_string))
                    .map_err(|e| e.to_string())?;
            }
        }
        csv.flush().map_err(|e| e.to_string())?;
    }
    drop(target);
    report_file
        .as_file()
        .sync_all()
        .map_err(|e| e.to_string())?;
    let sequence = context
        .sequence
        .checked_add(1)
        .ok_or("incremental batch number exhausted")?;
    let identity = serde_json::to_string(context.previous).map_err(|e| e.to_string())?;
    let marker = format!("{}{sequence:020}", context.prefix);
    #[cfg(feature = "fault-injection")]
    pause("HOPPIN_TEST_INCREMENTAL_BEFORE_WRITE", sequence)?;
    let mut writer = DbWriter::start_with_identity(
        context.output_url,
        context.output_table,
        context.write,
        context.source_name,
        Some((marker, identity)),
    );
    if writer.begin(&schema).is_err() {
        return Err(writer.failure());
    }
    if let Err(error) = snapshot.visit(|row| writer.write(row).map_err(std::io::Error::other)) {
        writer.abort();
        return Err(format!(
            "reconciliation snapshot could not be applied: {error}"
        ));
    }
    #[cfg(feature = "fault-injection")]
    if writer.prepare().is_err() {
        return Err(writer.failure());
    }
    #[cfg(feature = "fault-injection")]
    pause("HOPPIN_TEST_INCREMENTAL_PREPARED", sequence)?;
    let rows = writer.commit()?;
    #[cfg(feature = "fault-injection")]
    pause("HOPPIN_TEST_INCREMENTAL_COMMITTED", sequence)?;
    report_file.persist_noclobber(path).map_err(|e| {
        format!(
            "reconciliation committed, but missing-key report could not be published: {}",
            e.error
        )
    })?;
    Ok(Report {
        batches: 1,
        rows,
        missing,
    })
}

fn names_match(dialect: Dialect, left: &str, right: &str) -> bool {
    left == right || (dialect != Dialect::Postgres && left.eq_ignore_ascii_case(right))
}

fn text_key_type(dialect: Dialect, field: &hoppin_db::ColumnDef) -> bool {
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
async fn safe_unique_key(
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
fn sqlite_timestamp(value: &str) -> bool {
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

/// Decode the cursor columns projected as text by the source query. SQLite
/// includes storage classes so numeric keys retain numeric ordering.
fn cursor_mark(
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

fn latest(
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

fn validate_batch(batch: &CommittedBatch) -> Result<(), String> {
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

#[cfg(test)]
mod mysql_cursor_tests {
    use super::{
        CommittedBatch, CommittedWindow, Kind, Mark, Saved, mysql_cursor_kind, sqlite_timestamp,
        validate_batch,
    };

    #[test]
    fn sqlite_timestamp_requires_lexically_ordered_representation() {
        for value in [
            "2026-12-21 00:00:00",
            "2026-12-21 00:00:00.0",
            "2026-12-21 00:00:00.123456789",
        ] {
            assert!(sqlite_timestamp(value), "{value}");
        }
        for value in [
            "2026-12-21T00:00:00",
            "2026-12-21 00:00:00Z",
            "2026-02-30 00:00:00",
            "2026-12-21 00:00:00.1234567890",
            "2026-12-21",
        ] {
            assert!(!sqlite_timestamp(value), "{value}");
        }
    }

    #[test]
    fn old_checkpoints_remain_readable_and_unknown_windows_fail_closed() {
        let mark = Mark {
            column: "stamp".into(),
            value: "2026-12-21 12:00:00".into(),
            kind: Kind::Text,
            key: vec![Saved {
                column: "id".into(),
                value: Some("1".into()),
                kind: Kind::Number,
            }],
        };
        let old = CommittedBatch {
            definition: "pipeline".into(),
            mark: mark.clone(),
            window: None,
        };
        let json = serde_json::to_string(&old).unwrap();
        assert!(!json.contains("window"));
        let mut decoded: CommittedBatch = serde_json::from_str(&json).unwrap();
        assert!(validate_batch(&decoded).is_ok());
        decoded.window = Some(CommittedWindow {
            version: 2,
            previous: None,
            upper: mark.clone(),
            start_only: true,
        });
        assert!(validate_batch(&decoded).is_err());
        let window = decoded.window.as_mut().unwrap();
        window.version = 1;
        window.upper.key[0].column = "different".into();
        assert!(validate_batch(&decoded).is_err());
    }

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
