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

mod checks;
mod ledger;
mod reconcile;

use checks::*;
use ledger::*;
use reconcile::*;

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
        replace_by: _,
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
    let LookbackTarget {
        timestamp_precisions,
        timezone_columns,
        text_lengths,
        case_insensitive_output,
        text_primary_keys,
    } = if lookback.is_some() {
        check_lookback_target(
            &runtime,
            dialect,
            column,
            &mysql_types,
            &pk,
            output_url,
            output_table,
            &write,
        )?
    } else {
        LookbackTarget::default()
    };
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
        check_source_values(
            dialect,
            input_url,
            input_table,
            column,
            &cursor_columns,
            &pk,
            &text_primary_keys,
        )?;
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
