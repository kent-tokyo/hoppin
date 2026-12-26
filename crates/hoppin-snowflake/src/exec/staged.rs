//! Loading rows through a stage with `COPY INTO`.

use super::*;

/// Load rows into an empty temporary table through an external stage.
/// The source is fully read and uploaded before COPY; files are cleaned up
/// on success or failures before COPY. A failed COPY retains files for diagnosis.
pub async fn load_rows_staged<E: Executor, S: RowSource>(
    exec: &mut E,
    table: &str,
    source: &mut S,
    types: &[String],
    files: &mut dyn StageFiles,
) -> Result<u64, RunError> {
    load_stage_copy(
        exec,
        table,
        source,
        RunOptions::default(),
        &mut [],
        Some(types),
        files,
    )
    .await
    .map_err(|kind| RunError {
        kind,
        step: 0,
        rolled_back: false,
        rollback_error: None,
    })
}

pub(super) async fn load_stage_copy<E: Executor, S: RowSource>(
    exec: &mut E,
    stage_table: &str,
    source: &mut S,
    options: RunOptions,
    totals: &mut [(String, DecimalTotal)],
    types: Option<&[String]>,
    files: &mut dyn StageFiles,
) -> Result<u64, RunErrorKind> {
    let mut writer = StageWriter::new().map_err(RunErrorKind::Source)?;
    let result = copy_into(
        exec,
        stage_table,
        source,
        StageCopyOptions {
            run: options,
            types,
        },
        totals,
        files,
        &mut writer,
    )
    .await;
    // Even if source reading failed, wait for pending uploads before deleting
    // their remote objects or the local temporary directory.
    let finish = files.finish_uploads();
    let result = match result {
        Ok(rows) => finish.map(|()| rows).map_err(RunErrorKind::Sql),
        Err(error) => Err(error),
    };
    if writer.uploaded.is_empty() {
        return result;
    }
    if result.is_ok() || !writer.copied {
        // Done, or stopped before COPY (a bad row, a refused upload): the
        // files are of no use.
        if let Err(e) = files.remove(&writer.uploaded) {
            // The rows are in; leftover files only cost storage.
            eprintln!(
                "warning: could not delete the stage files in {}: {e}",
                files.location()
            );
        }
    } else {
        // Kept to see what Snowflake was given (its error names the file
        // and line).
        eprintln!(
            "the stage files are kept in {} for a look; delete them when done",
            files.location()
        );
    }
    result
}

pub(super) struct StageCopyOptions<'a> {
    pub(super) run: RunOptions,
    pub(super) types: Option<&'a [String]>,
}

pub(super) async fn copy_into<E: Executor, S: RowSource>(
    exec: &mut E,
    stage_table: &str,
    source: &mut S,
    options: StageCopyOptions<'_>,
    totals: &mut [(String, DecimalTotal)],
    files: &mut dyn StageFiles,
    writer: &mut StageWriter,
) -> Result<u64, RunErrorKind> {
    let columns = source.columns().to_vec();
    if columns.is_empty() {
        return Err(RunErrorKind::BadSource("the source has no columns".into()));
    }
    let width = columns.len();
    let types = options.types;
    if types.is_some_and(|types| types.len() != width) {
        return Err(RunErrorKind::BadSource(
            "column types do not match source columns".into(),
        ));
    }
    let sums = sum_positions(&columns, totals);
    let file_rows = options.run.file_rows.max(1) as u64;
    let location = files.location().to_string();
    let upload = |e: String| RunErrorKind::Sql(format!("uploading to {location}: {e}"));
    let mut total = 0u64;
    let mut line = Vec::new();
    while let Some(mut row) = source.next_row().map_err(RunErrorKind::Source)? {
        prepare_row(&mut row, width, total + 1, &sums, totals)?;
        if let Some(types) = types {
            validate_json_row(&row, &columns, types, total + 1)?;
        }
        line.clear();
        csv_line(&row, &mut line);
        writer.write(&line).map_err(RunErrorKind::Source)?;
        total += 1;
        if total.is_multiple_of(file_rows) {
            writer.finish_file(files).map_err(upload)?;
        }
    }
    writer.finish_file(files).map_err(upload)?;
    writer.finish_compression(files).map_err(upload)?;
    files.finish_uploads().map_err(upload)?;
    if total == 0 {
        return Ok(0);
    }
    let cols = columns
        .iter()
        .map(|c| crate::replace::quote_ident(c))
        .collect::<Vec<_>>()
        .join(", ");
    writer.copied = true;
    for chunk in writer.uploaded.chunks(COPY_MAX_FILES) {
        let names = chunk
            .iter()
            .map(|n| crate::replace::quote_str(n))
            .collect::<Vec<_>>()
            .join(", ");
        let from = if let Some(types) = types.filter(|types| needs_parsing(types)) {
            let expressions = parsed_columns(types, "t.$");
            format!("(SELECT {expressions} FROM {} t)", files.location())
        } else {
            files.location().to_string()
        };
        let sql = format!(
            "COPY INTO {stage_table} ({cols})\n  FROM {from}\n  FILES = ({names})\n  {COPY_FILE_FORMAT}\n  ON_ERROR = ABORT_STATEMENT"
        );
        exec.execute(&sql)
            .await
            .map_err(|e| RunErrorKind::Sql(e.0))?;
    }
    let loaded = exec
        .query_i64(&format!("SELECT COUNT(*) FROM {stage_table}"))
        .await
        .map_err(|e| RunErrorKind::Sql(e.0))?;
    if loaded != total as i64 {
        return Err(RunErrorKind::Check {
            reason: format!(
                "COPY INTO loaded {loaded} rows from {} files, but {total} were written",
                writer.uploaded.len()
            ),
            value: loaded,
        });
    }
    Ok(total)
}

pub(super) async fn load_stage<E: Executor, S: RowSource>(
    exec: &mut E,
    stage_table: &str,
    source: &mut S,
    options: RunOptions,
    totals: &mut [(String, DecimalTotal)],
    types: Option<&[String]>,
) -> Result<u64, RunErrorKind> {
    let columns = source.columns().to_vec();
    let sums = sum_positions(&columns, totals);
    if columns.is_empty() {
        return Err(RunErrorKind::BadSource("the source has no columns".into()));
    }
    let width = columns.len();
    if types.is_some_and(|types| types.len() != width) {
        return Err(RunErrorKind::BadSource(
            "column types do not match source columns".into(),
        ));
    }
    let cols = columns
        .iter()
        .map(|c| crate::replace::quote_ident(c))
        .collect::<Vec<_>>()
        .join(", ");
    let placeholders = format!("({})", vec!["?"; width].join(", "));
    let per_batch = options
        .batch_rows
        .min(MAX_VALUES_ROWS)
        .min(options.batch_values / width)
        .max(1);

    let mut total = 0u64;
    let mut batch: Vec<Option<String>> = Vec::with_capacity(per_batch * width);
    let mut in_batch = 0usize;
    loop {
        let row = source.next_row().map_err(RunErrorKind::Source)?;
        let done = row.is_none();
        if let Some(mut row) = row {
            let number = total + in_batch as u64 + 1;
            prepare_row(&mut row, width, number, &sums, totals)?;
            if let Some(types) = types {
                validate_json_row(&row, &columns, types, number)?;
            }
            batch.extend(row);
            in_batch += 1;
        }
        if in_batch > 0 && (in_batch == per_batch || done) {
            let sql = insert_sql(stage_table, &cols, &placeholders, in_batch, types);
            exec.execute_bound(&sql, std::mem::take(&mut batch))
                .await
                .map_err(|e| RunErrorKind::Sql(e.0))?;
            total += in_batch as u64;
            in_batch = 0;
        }
        if done {
            return Ok(total);
        }
    }
}

/// Whether a column cannot take bound or staged text as it is.
fn needs_parsing(types: &[String]) -> bool {
    types
        .iter()
        .any(|t| matches!(t.as_str(), "VARIANT" | "OBJECT" | "ARRAY" | "BINARY"))
}

/// The select list over text columns named `{prefix}1`, `{prefix}2`, …
fn parsed_columns(types: &[String], prefix: &str) -> String {
    types
        .iter()
        .enumerate()
        .map(|(i, ty)| {
            let column = format!("{prefix}{}", i + 1);
            match ty.as_str() {
                "VARIANT" => format!("PARSE_JSON({column})"),
                "OBJECT" => format!("PARSE_JSON({column})::OBJECT"),
                "ARRAY" => format!("PARSE_JSON({column})::ARRAY"),
                "BINARY" => format!("TO_BINARY({column}, 'HEX')"),
                _ => column,
            }
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// The `INSERT` of one batch of bound rows. Snowflake cannot implicitly
/// insert VARCHAR into semi-structured columns, so those are parsed in a
/// SELECT over the bound VALUES; BINARY is read as HEX whatever the session's
/// `BINARY_INPUT_FORMAT` says.
pub fn insert_sql(
    table: &str,
    names: &str,
    placeholders: &str,
    batch_rows: usize,
    types: Option<&[String]>,
) -> String {
    let values = vec![placeholders; batch_rows].join(", ");
    match types.filter(|types| needs_parsing(types)) {
        Some(types) => {
            let columns = parsed_columns(types, "column");
            format!("INSERT INTO {table} ({names}) SELECT {columns} FROM VALUES {values}")
        }
        None => format!("INSERT INTO {table} ({names}) VALUES {values}"),
    }
}

/// OBJECT and ARRAY casts return NULL on a mismatch, so check before sending.
fn validate_json_row(
    row: &[Option<String>],
    columns: &[String],
    types: &[String],
    number: u64,
) -> Result<(), RunErrorKind> {
    for (i, ty) in types.iter().enumerate() {
        if matches!(ty.as_str(), "VARIANT" | "OBJECT" | "ARRAY")
            && let Some(text) = &row[i]
        {
            validate_json_value(ty, text).map_err(|e| {
                RunErrorKind::BadSource(format!("row {number}, column {}: {e}", columns[i]))
            })?;
        }
    }
    Ok(())
}
