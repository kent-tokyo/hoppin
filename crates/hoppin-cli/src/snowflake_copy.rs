//! Load existing staged files with Snowflake COPY INTO.
use hoppin_core::data::{DataError, RecordSink, Row, Schema};
use hoppin_snowflake::Executor;
use hoppin_snowflake::staged_copy::{
    CopyOptions, CopyReport, FileFormat, OnError, build_copy_sql, check_csv_header,
};

const HELP: &str = "\
hoppin snowflake-copy --table DB.SCHEMA.TABLE --stage @DB.SCHEMA.STAGE[/path] --format csv|json|parquet|avro|orc|xml [--file NAME ...] [--execute]\n\
Without --execute prints the SQL. FILES are relative to the stage path;\n\
without --file Snowflake loads all eligible files under the stage path.\n\
--validate reports errors without loading. --on-error accepts abort, continue,\n\
skip-file, skip-file-N or skip-file-N%. Partial loads exit with status 1.\n\
--match-by-name parses CSV headers and matches case-insensitively. --force permits reloading.
\
--min-rows N requires at least N rows per file and rolls back the load on failure.
\
--json returns the query ID and per-file results.
\
--header-format NAME --required-column NAME ... checks exact CSV headers before COPY.
\
Credentials come from HOPPIN_SNOWFLAKE_* environment variables.\n";

struct CsvReport {
    writer: csv::Writer<std::io::Stdout>,
    errors_index: Option<usize>,
    status_index: Option<usize>,
    has_errors: bool,
}
impl RecordSink for CsvReport {
    fn begin(&mut self, schema: &Schema) -> Result<(), DataError> {
        self.errors_index = schema
            .fields
            .iter()
            .position(|f| f.name.eq_ignore_ascii_case("errors_seen"));
        self.status_index = schema
            .fields
            .iter()
            .position(|f| f.name.eq_ignore_ascii_case("status"));
        self.writer
            .write_record(schema.names())
            .map_err(|e| DataError::new(Default::default(), e.to_string()))
    }
    fn write(&mut self, row: &Row) -> Result<Option<String>, DataError> {
        if let Some(value) = self.errors_index.and_then(|i| row.values.get(i)) {
            self.has_errors |= value.to_string().parse::<u64>().map_or(true, |n| n > 0);
        }
        if let Some(value) = self.status_index.and_then(|i| row.values.get(i)) {
            let status = value.to_string();
            self.has_errors |= status.eq_ignore_ascii_case("PARTIALLY_LOADED")
                || status.eq_ignore_ascii_case("LOAD_FAILED");
        }
        self.writer
            .write_record(row.values.iter().map(ToString::to_string))
            .map_err(|e| DataError::new(Default::default(), e.to_string()))?;
        Ok(None)
    }
    fn finish(&mut self) -> Result<(), DataError> {
        self.writer
            .flush()
            .map_err(|e| DataError::new(Default::default(), e.to_string()))
    }
}

pub fn run(args: &[String]) -> Result<u8, String> {
    let mut table = None;
    let mut stage = None;
    let mut format = None;
    let mut files = Vec::new();
    let mut execute = false;
    let mut on_error = None;
    let mut validate = false;
    let mut match_by_name = false;
    let mut force = false;
    let mut min_rows = None;
    let mut header_format = None;
    let mut columns = Vec::new();
    let mut json = false;
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        let mut value = || {
            it.next()
                .cloned()
                .ok_or_else(|| format!("{arg} needs a value"))
        };
        match arg.as_str() {
            "--help" | "-h" => {
                print!("{HELP}");
                return Ok(0);
            }
            "--table" => table = Some(value()?),
            "--stage" => stage = Some(value()?),
            "--format" => {
                let name = value()?;
                format = Some(
                    FileFormat::parse(&name)
                        .ok_or_else(|| format!("unknown file format {name}"))?,
                );
            }
            "--file" => files.push(value()?),
            "--execute" => execute = true,
            "--on-error" => on_error = Some(OnError::parse(&value()?)?),
            "--validate" => validate = true,
            "--match-by-name" => match_by_name = true,
            "--header-format" => header_format = Some(value()?),
            "--required-column" => columns.push(value()?),
            "--force" => force = true,
            "--min-rows" => {
                min_rows = Some(
                    value()?
                        .parse::<u64>()
                        .ok()
                        .filter(|n| *n > 0)
                        .ok_or("--min-rows must be a positive integer")?,
                );
            }
            "--json" => json = true,
            _ => return Err(format!("unknown argument {arg}")),
        }
    }
    if validate && on_error.is_some() {
        return Err("--validate cannot be combined with --on-error".into());
    }
    if validate && (json || min_rows.is_some()) {
        return Err("--validate cannot be combined with --json or --min-rows".into());
    }
    if (header_format.is_some() || !columns.is_empty())
        && (!match_by_name || files.is_empty() || columns.is_empty() || header_format.is_none())
    {
        return Err("header checking requires --match-by-name, explicit --file entries, --header-format and --required-column".into());
    }
    let stage = stage.ok_or("--stage is required")?;
    let sql = build_copy_sql(
        &table.ok_or("--table is required")?,
        &stage,
        &files,
        format.ok_or("--format is required")?,
        CopyOptions {
            on_error: on_error.unwrap_or_default(),
            validate,
            match_by_name,
            force,
        },
    )?;
    if !execute {
        println!("{sql}");
        return Ok(0);
    }
    let config = hoppin_snowflake::SnowflakeConfig::from_env().map_err(|e| e.to_string())?;
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    rt.block_on(async {
        let mut session = hoppin_snowflake::connect(&config)
            .await
            .map_err(|e| e.to_string())?;
        if let Some(format) = &header_format {
            for file in &files {
                if let Err(error) = check_csv_header(&mut session, &stage, file, format, &columns).await {
                    if json {
                        println!("{}", serde_json::json!({"ok": false, "status": error.status, "file": file, "error": error.message}));
                        return Ok(1);
                    }
                    return Err(error.to_string());
                }
            }
        }
        if min_rows.is_some() || json {
            return run_reported(&mut session, &sql, &files, min_rows, json).await;
        }
        let mut report = CsvReport {
            writer: csv::Writer::from_writer(std::io::stdout()),
            errors_index: None,
            status_index: None,
            has_errors: false,
        };
        let rows = session
            .copy_query(&sql, &mut report)
            .await
            .map_err(|e| e.to_string())?;
        Ok(u8::from(report.has_errors || (validate && rows > 0)))
    })
}

async fn run_reported(
    session: &mut hoppin_snowflake::SnowflakeSession,
    sql: &str,
    files: &[String],
    min_rows: Option<u64>,
    json: bool,
) -> Result<u8, String> {
    if min_rows.is_some() {
        session
            .execute("BEGIN TRANSACTION")
            .await
            .map_err(|e| e.to_string())?;
    }
    let mut report = CopyReport::default();
    let result = session.copy_query_with_id(sql, &mut report).await;
    let query_id = match result {
        Ok((_, id)) => id,
        Err(error) => {
            if min_rows.is_some() {
                session
                    .execute("ROLLBACK")
                    .await
                    .map_err(|rollback| format!("{error}; rollback failed: {rollback}"))?;
            }
            if json {
                println!(
                    "{}",
                    serde_json::json!({"ok": false, "status": "error", "query_id": error.query_id, "error": error.error.to_string()})
                );
                return Ok(1);
            }
            return Err(error.to_string());
        }
    };
    let status = if report.files.is_empty() {
        if files.is_empty() {
            "no_files_processed"
        } else {
            "files_unprocessed"
        }
    } else if report.files.iter().any(|file| !file.loaded()) {
        "file_failed"
    } else if !files.is_empty() && report.files.len() != files.len() {
        "files_unprocessed"
    } else if report
        .files
        .iter()
        .any(|file| file.rows_loaded < min_rows.unwrap_or(1))
    {
        "insufficient_rows"
    } else {
        "loaded"
    };
    let ok = status == "loaded";
    if min_rows.is_some() {
        session
            .execute(if ok { "COMMIT" } else { "ROLLBACK" })
            .await
            .map_err(|e| e.to_string())?;
    }
    if json {
        let files = report
            .files
            .iter()
            .map(|file| {
                serde_json::json!({
                    "file": file.file, "status": file.status, "rows_parsed": file.rows_parsed,
                    "rows_loaded": file.rows_loaded, "errors_seen": file.errors_seen, "first_error": file.first_error,
                })
            })
            .collect::<Vec<_>>();
        println!(
            "{}",
            serde_json::json!({
                "ok": ok, "status": status, "query_id": query_id, "files": files, "message": report.message,
                "committed": min_rows.map(|_| ok),
            })
        );
    } else {
        println!("{status} ({query_id})");
        for file in report.files {
            println!(
                "{}: {} ({} rows loaded, {} errors)",
                file.file, file.status, file.rows_loaded, file.errors_seen
            );
        }
    }
    Ok(u8::from(!ok))
}
