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
--expected-rows FILE=N requires an exact positive count for each --file and rolls back mismatches.
\
--json returns the query ID and per-file results.
\
--header-format NAME --required-column NAME ... checks exact CSV headers before COPY.
\
Credentials come from HOPPIN_SNOWFLAKE_* environment variables, or from\n\
HOPPIN_SNOWFLAKE_NAME_* with --connection NAME.\n";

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
    let mut expected_args = Vec::new();
    let mut header_format = None;
    let mut columns = Vec::new();
    let mut connection = None;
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
            "--connection" => connection = Some(value()?),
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
            "--expected-rows" => expected_args.push(value()?),
            "--json" => json = true,
            _ => return Err(format!("unknown argument {arg}")),
        }
    }
    if validate && on_error.is_some() {
        return Err("--validate cannot be combined with --on-error".into());
    }
    if validate && (json || min_rows.is_some() || !expected_args.is_empty()) {
        return Err(
            "--validate cannot be combined with --json, --min-rows or --expected-rows".into(),
        );
    }
    if (header_format.is_some() || !columns.is_empty())
        && (!match_by_name || files.is_empty() || columns.is_empty() || header_format.is_none())
    {
        return Err("header checking requires --match-by-name, explicit --file entries, --header-format and --required-column".into());
    }
    let stage = stage.ok_or("--stage is required")?;
    let expected_rows = parse_expected_rows(&files, &expected_args, min_rows)?;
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
    let config = hoppin_snowflake::SnowflakeConfig::from_connection(connection.as_deref())
        .map_err(|e| e.to_string())?;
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
        if min_rows.is_some() || expected_rows.is_some() || json {
            return run_reported(&mut session, &sql, &stage, &files, min_rows, expected_rows.as_deref(), json).await;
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

fn parse_expected_rows(
    files: &[String],
    args: &[String],
    min_rows: Option<u64>,
) -> Result<Option<Vec<u64>>, String> {
    if args.is_empty() {
        return Ok(None);
    }
    if files.is_empty() {
        return Err("--expected-rows requires explicit --file entries".into());
    }
    let mut counts = std::collections::HashMap::new();
    for arg in args {
        let (file, count) = arg
            .rsplit_once('=')
            .ok_or("--expected-rows must be FILE=N")?;
        if file.is_empty() {
            return Err("--expected-rows file name must not be empty".into());
        }
        let count = count
            .parse::<u64>()
            .ok()
            .filter(|count| *count > 0)
            .ok_or("--expected-rows count must be a positive integer")?;
        if min_rows.is_some_and(|minimum| count < minimum) {
            return Err("--expected-rows count cannot be smaller than --min-rows".into());
        }
        if counts.insert(file, count).is_some() {
            return Err(format!("duplicate --expected-rows for {file:?}"));
        }
    }
    if let Some(file) = counts
        .keys()
        .find(|file| !files.iter().any(|candidate| candidate == **file))
    {
        return Err(format!(
            "--expected-rows names a file not specified by --file: {file:?}"
        ));
    }
    let result = files
        .iter()
        .map(|file| {
            counts
                .get(file.as_str())
                .copied()
                .ok_or_else(|| format!("missing --expected-rows for {file:?}"))
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(Some(result))
}

trait ReportedCopySession {
    async fn statement(&mut self, sql: &str) -> Result<(), String>;
    async fn copy(
        &mut self,
        sql: &str,
        report: &mut CopyReport,
    ) -> Result<String, hoppin_snowflake::QueryReportError>;
}

impl ReportedCopySession for hoppin_snowflake::SnowflakeSession {
    async fn statement(&mut self, sql: &str) -> Result<(), String> {
        self.execute(sql).await.map_err(|error| error.to_string())
    }
    async fn copy(
        &mut self,
        sql: &str,
        report: &mut CopyReport,
    ) -> Result<String, hoppin_snowflake::QueryReportError> {
        self.copy_query_with_id(sql, report).await.map(|(_, id)| id)
    }
}

async fn run_reported(
    session: &mut impl ReportedCopySession,
    sql: &str,
    stage: &str,
    files: &[String],
    min_rows: Option<u64>,
    expected_rows: Option<&[u64]>,
    json: bool,
) -> Result<u8, String> {
    let guarded = min_rows.is_some() || expected_rows.is_some();
    if guarded && let Err(error) = session.statement("BEGIN TRANSACTION").await {
        if json {
            println!(
                "{}",
                serde_json::json!({
                    "ok": false, "status": "begin_failed", "query_id": null,
                    "error": error, "committed": false,
                })
            );
            return Ok(1);
        }
        return Err(error);
    }
    let mut report = CopyReport::default();
    let result = session.copy(sql, &mut report).await;
    let query_id = match result {
        Ok(id) => id,
        Err(error) => {
            if guarded && let Err(rollback) = session.statement("ROLLBACK").await {
                if json {
                    println!(
                        "{}",
                        serde_json::json!({
                            "ok": false, "status": "rollback_failed", "query_id": error.query_id,
                            "error": error.error.to_string(), "rollback_error": rollback.to_string(),
                            "committed": null,
                        })
                    );
                    return Ok(1);
                }
                return Err(format!("{error}; rollback failed: {rollback}"));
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
    let status = classify_report(&report, &query_id, stage, files, min_rows, expected_rows);
    let ok = status == "loaded";
    if guarded {
        let command = if ok { "COMMIT" } else { "ROLLBACK" };
        if let Err(error) = session.statement(command).await {
            let txn_status = if ok {
                "commit_unknown"
            } else {
                "rollback_failed"
            };
            if json {
                println!(
                    "{}",
                    serde_json::json!({
                        "ok": false, "status": txn_status, "query_id": query_id,
                        "copy_status": status,
                        "files": report_json_files(&report, stage, files, expected_rows),
                        "error": error.to_string(), "committed": null,
                    })
                );
                return Ok(1);
            }
            return Err(format!("{txn_status} after COPY {query_id}: {error}"));
        }
    }
    if json {
        let files = report_json_files(&report, stage, files, expected_rows);
        println!(
            "{}",
            serde_json::json!({
                "ok": ok, "status": status, "query_id": query_id, "files": files, "message": report.message,
                "committed": guarded.then_some(ok),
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

fn report_json_files(
    report: &CopyReport,
    stage: &str,
    files: &[String],
    expected_rows: Option<&[u64]>,
) -> Vec<serde_json::Value> {
    let mapping = report_file_mapping(report, stage, files);
    report.files.iter().enumerate().map(|(index, file)| {
        let expected = mapping.as_ref().and_then(|mapping| mapping.get(index))
            .and_then(|index| expected_rows.and_then(|counts| counts.get(*index)));
        serde_json::json!({
            "file": file.file, "status": file.status, "rows_parsed": file.rows_parsed,
            "rows_loaded": file.rows_loaded, "errors_seen": file.errors_seen, "first_error": file.first_error,
            "expected_rows": expected,
        })
    }).collect()
}

fn classify_report(
    report: &CopyReport,
    query_id: &str,
    stage: &str,
    files: &[String],
    min_rows: Option<u64>,
    expected_rows: Option<&[u64]>,
) -> &'static str {
    if query_id.trim().is_empty() {
        return "missing_query_id";
    }
    if report.files.is_empty() {
        if files.is_empty() {
            "no_files_processed"
        } else {
            "files_unprocessed"
        }
    } else if report.files.iter().any(|file| !file.loaded()) {
        "file_failed"
    } else if report
        .files
        .iter()
        .map(|file| &file.file)
        .collect::<std::collections::HashSet<_>>()
        .len()
        != report.files.len()
    {
        "duplicate_result_files"
    } else if !files.is_empty() && report_file_mapping(report, stage, files).is_none() {
        "files_unprocessed"
    } else if report
        .files
        .iter()
        .any(|file| file.rows_loaded < min_rows.unwrap_or(1))
    {
        "insufficient_rows"
    } else if expected_rows.is_some_and(|counts| {
        report_file_mapping(report, stage, files).is_none_or(|mapping| {
            mapping.len() != counts.len()
                || mapping.iter().enumerate().any(|(i, &file)| {
                    counts
                        .get(file)
                        .is_none_or(|&expected| report.files[i].rows_loaded != expected)
                })
        })
    }) {
        "unexpected_row_count"
    } else {
        "loaded"
    }
}

fn report_file_mapping(report: &CopyReport, stage: &str, files: &[String]) -> Option<Vec<usize>> {
    if report.files.len() != files.len() {
        return None;
    }
    let stage_path = stage.split_once('/').map_or("", |(_, path)| path);
    let expected: Vec<_> = files
        .iter()
        .map(|file| format!("{stage_path}{file}"))
        .collect();
    let mut matched = vec![false; files.len()];
    let mut mapping = Vec::with_capacity(files.len());
    for result in &report.files {
        let matches: Vec<_> = expected
            .iter()
            .enumerate()
            .filter(|(_, name)| {
                result.file == **name
                    || result
                        .file
                        .strip_suffix(name.as_str())
                        .is_some_and(|prefix| prefix.ends_with('/'))
            })
            .map(|(index, _)| index)
            .collect();
        let [index] = matches.as_slice() else {
            return None;
        };
        if std::mem::replace(&mut matched[*index], true) {
            return None;
        }
        mapping.push(*index);
    }
    matched.into_iter().all(|value| value).then_some(mapping)
}

#[cfg(test)]
mod tests {
    use super::*;
    use hoppin_snowflake::staged_copy::FileResult;

    fn result(file: &str) -> FileResult {
        FileResult {
            file: file.into(),
            status: "LOADED".into(),
            rows_parsed: 2,
            rows_loaded: 2,
            errors_seen: 0,
            first_error: None,
        }
    }

    #[test]
    fn expected_counts_validate_full_file_set_and_positive_values() {
        let files = vec!["a.csv".into(), "x=y.csv".into()];
        let args = |values: &[&str]| values.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(
            parse_expected_rows(&files, &args(&["x=y.csv=7", "a.csv=3"]), None).unwrap(),
            Some(vec![3, 7])
        );
        for invalid in [
            vec!["a.csv=3"],
            vec!["a.csv=3", "x=y.csv=0"],
            vec!["a.csv=3", "x=y.csv=-1"],
            vec!["a.csv=3", "x=y.csv=1.2"],
            vec!["a.csv=3", "x=y.csv=18446744073709551616"],
            vec!["a.csv=3", "a.csv=3", "x=y.csv=7"],
            vec!["a.csv=3", "other=7"],
            vec!["a.csv=3", "=7"],
            vec!["a.csv=3", "x=y.csv"],
            vec!["a.csv=3", "x=y.csv="],
        ] {
            assert!(
                parse_expected_rows(&files, &args(&invalid), None).is_err(),
                "{invalid:?}"
            );
        }
        assert!(parse_expected_rows(&[], &args(&["a.csv=3"]), None).is_err());
        assert!(parse_expected_rows(&files, &args(&["a.csv=3", "x=y.csv=7"]), Some(4)).is_err());
        assert_eq!(parse_expected_rows(&files, &[], Some(4)).unwrap(), None);
    }

    #[tokio::test]
    async fn expected_counts_are_per_file_and_rollback_even_when_totals_match() {
        let files = vec!["a.csv".into(), "b.csv".into()];
        let mut a = result("s3://bucket/input/a.csv");
        a.rows_loaded = 1;
        a.rows_parsed = 1;
        let mut b = result("s3://bucket/input/b.csv");
        b.rows_loaded = 3;
        b.rows_parsed = 3;
        let mut session = FakeSession {
            id: "id".into(),
            ..Default::default()
        };
        session.report.files = vec![b, a];
        let json = report_json_files(&session.report, "@S/input/", &files, Some(&[2, 2]));
        assert_eq!(json[0]["rows_loaded"], 3);
        assert_eq!(json[0]["expected_rows"], 2);
        assert_eq!(json[1]["rows_loaded"], 1);
        assert_eq!(json[1]["expected_rows"], 2);
        let reversed = report_json_files(&session.report, "@S/input/", &files, Some(&[1, 3]));
        assert_eq!(reversed[0]["expected_rows"], 3);
        assert_eq!(reversed[1]["expected_rows"], 1);
        assert_eq!(
            classify_report(
                &session.report,
                "id",
                "@S/input/",
                &files,
                None,
                Some(&[2, 2])
            ),
            "unexpected_row_count"
        );
        assert_eq!(
            run_reported(
                &mut session,
                "COPY",
                "@S/input/",
                &files,
                None,
                Some(&[2, 2]),
                true
            )
            .await
            .unwrap(),
            1
        );
        assert_eq!(session.calls, ["BEGIN TRANSACTION", "COPY", "ROLLBACK"]);

        let mut session = FakeSession {
            id: "id".into(),
            ..Default::default()
        };
        let mut a = result("s3://bucket/input/a.csv");
        a.rows_loaded = 1;
        a.rows_parsed = 1;
        let mut b = result("s3://bucket/input/b.csv");
        b.rows_loaded = 3;
        b.rows_parsed = 3;
        session.report.files = vec![b, a];
        assert_eq!(
            run_reported(
                &mut session,
                "COPY",
                "@S/input/",
                &files,
                None,
                Some(&[1, 3]),
                true
            )
            .await
            .unwrap(),
            0
        );
        assert_eq!(session.calls, ["BEGIN TRANSACTION", "COPY", "COMMIT"]);
    }

    #[derive(Default)]
    struct FakeSession {
        calls: Vec<String>,
        report: CopyReport,
        fail_copy: bool,
        fail_statement: Option<&'static str>,
        id: String,
    }

    impl ReportedCopySession for FakeSession {
        async fn statement(&mut self, sql: &str) -> Result<(), String> {
            self.calls.push(sql.into());
            if self.fail_statement == Some(sql) {
                Err("statement failed".into())
            } else {
                Ok(())
            }
        }
        async fn copy(
            &mut self,
            _sql: &str,
            report: &mut CopyReport,
        ) -> Result<String, hoppin_snowflake::QueryReportError> {
            self.calls.push("COPY".into());
            if self.fail_copy {
                return Err(hoppin_snowflake::QueryReportError {
                    query_id: Some("copy-id".into()),
                    error: hoppin_snowflake::exec::ExecError("copy failed".into()),
                });
            }
            *report = std::mem::take(&mut self.report);
            Ok(self.id.clone())
        }
    }

    #[tokio::test]
    async fn guarded_copy_commits_only_a_valid_report_and_reports_failures() {
        let files = vec!["a.csv".into()];
        for (name, fail_copy, fail_statement, id, file, expected_calls, expected_status) in [
            (
                "success",
                false,
                None,
                "id",
                "a.csv",
                vec!["BEGIN TRANSACTION", "COPY", "COMMIT"],
                0,
            ),
            (
                "wrong file",
                false,
                None,
                "id",
                "b.csv",
                vec!["BEGIN TRANSACTION", "COPY", "ROLLBACK"],
                1,
            ),
            (
                "missing query id",
                false,
                None,
                "",
                "a.csv",
                vec!["BEGIN TRANSACTION", "COPY", "ROLLBACK"],
                1,
            ),
            (
                "copy fails",
                true,
                None,
                "id",
                "a.csv",
                vec!["BEGIN TRANSACTION", "COPY", "ROLLBACK"],
                1,
            ),
            (
                "rollback fails",
                true,
                Some("ROLLBACK"),
                "id",
                "a.csv",
                vec!["BEGIN TRANSACTION", "COPY", "ROLLBACK"],
                1,
            ),
            (
                "commit unknown",
                false,
                Some("COMMIT"),
                "id",
                "a.csv",
                vec!["BEGIN TRANSACTION", "COPY", "COMMIT"],
                1,
            ),
            (
                "begin fails",
                false,
                Some("BEGIN TRANSACTION"),
                "id",
                "a.csv",
                vec!["BEGIN TRANSACTION"],
                2,
            ),
        ] {
            let mut session = FakeSession {
                fail_copy,
                fail_statement,
                id: id.into(),
                ..Default::default()
            };
            session.report.files.push(result(file));
            let status =
                run_reported(&mut session, "COPY", "@S", &files, Some(1), None, true).await;
            assert_eq!(
                status.unwrap(),
                if expected_status == 2 {
                    1
                } else {
                    expected_status
                },
                "{name}"
            );
            assert_eq!(session.calls, expected_calls, "{name}");
        }
    }

    #[test]
    fn report_requires_each_requested_object_once() {
        let files = vec!["a.csv".into(), "nested/b.csv".into()];
        let mut report = CopyReport::default();
        report.files = vec![
            result("s3://bucket/incoming/a.csv"),
            result("s3://bucket/incoming/nested/b.csv"),
        ];
        let classify = |report: &CopyReport| {
            classify_report(
                report,
                "query-id",
                "@STAGE/incoming/",
                &files,
                Some(1),
                None,
            )
        };
        assert_eq!(classify(&report), "loaded");
        report.files[1].file = "s3://bucket/incoming/other.csv".into();
        assert_eq!(classify(&report), "files_unprocessed");
        report.files[1].file = report.files[0].file.clone();
        assert_eq!(classify(&report), "duplicate_result_files");
        report.files[1].file = "s3://bucket/other/nested/b.csv".into();
        assert_eq!(classify(&report), "files_unprocessed");
        report.files.pop();
        assert_eq!(classify(&report), "files_unprocessed");
    }

    #[test]
    fn report_rejects_ambiguous_suffixes_and_bad_outcomes() {
        let mut report = CopyReport::default();
        report.files = vec![result("s3://bucket/x/a.csv"), result("s3://bucket/a.csv")];
        let names = vec!["a.csv".into(), "x/a.csv".into()];
        assert_eq!(
            classify_report(&report, "id", "@S", &names, Some(1), None),
            "files_unprocessed"
        );
        let names = vec!["x/a.csv".into(), "a.csv".into()];
        report.files[0].file = "s3://bucket/x/a.csv".into();
        report.files[1].file = "s3://bucket/a.csv".into();
        assert_eq!(
            classify_report(&report, "", "@S", &names, Some(1), None),
            "missing_query_id"
        );
        report.files[0].rows_parsed = 3;
        assert_eq!(
            classify_report(&report, "id", "@S", &names, Some(1), None),
            "file_failed"
        );
        report.files[0].rows_parsed = 2;
        report.files[0].first_error = Some("bad row".into());
        assert_eq!(
            classify_report(&report, "id", "@S", &names, Some(1), None),
            "file_failed"
        );
        report.files[0].first_error = None;
        report.files[0].errors_seen = 1;
        assert_eq!(
            classify_report(&report, "id", "@S", &names, Some(1), None),
            "file_failed"
        );
        report.files[0].errors_seen = 0;
        report.files[0].status = "PARTIALLY_LOADED".into();
        assert_eq!(
            classify_report(&report, "id", "@S", &names, Some(1), None),
            "file_failed"
        );
        report.files.clear();
        assert_eq!(
            classify_report(&report, "id", "@S", &names, Some(1), None),
            "files_unprocessed"
        );
        assert_eq!(
            classify_report(&report, "id", "@S", &[], Some(1), None),
            "no_files_processed"
        );
        report.files.push(result("a.csv"));
        assert_eq!(
            classify_report(&report, "id", "@S", &[], Some(3), None),
            "insufficient_rows"
        );
    }
}
