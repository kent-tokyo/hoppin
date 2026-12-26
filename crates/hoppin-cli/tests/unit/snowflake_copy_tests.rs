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
        let status = run_reported(&mut session, "COPY", "@S", &files, Some(1), None, true).await;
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
