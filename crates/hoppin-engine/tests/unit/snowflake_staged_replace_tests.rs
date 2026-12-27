use super::*;
use hoppin_snowflake::staged_copy::FileResult;

fn manifest() -> Manifest {
    toml::from_str(
        r#"
target = "DB.PUBLIC.TARGET"
stage = "@DB.PUBLIC.STAGE/runs/run123"
run-id = "run123"
work-table = "DB.PUBLIC.WORK"
header-format = "DB.PUBLIC.HEADER"
columns = ["MONTH", "VALUE"]
scope-columns = ["MONTH"]
scopes = [["2026-04"]]
normalize-set = '"VALUE" = TRIM("VALUE")'
[[files]]
name = "first.csv"
rows = 1
[[files]]
name = "second.csv"
rows = 2
"#,
    )
    .unwrap()
}

#[derive(Default)]
struct Fake {
    calls: Vec<String>,
    failure: &'static str,
    target_rows: i64,
    work_rows: i64,
    old_target: Option<i64>,
    copy_count: usize,
    rollback_fails: bool,
    transaction_checks: usize,
    target_values: Vec<String>,
    old_values: Option<Vec<String>>,
    work_values: Vec<String>,
}

impl Fake {
    fn new(failure: &'static str) -> Self {
        Self {
            target_rows: 2,
            failure,
            target_values: vec!["old-A".into(), "old-B".into()],
            ..Self::default()
        }
    }
}

impl StagedSession for Fake {
    async fn check_header(
        &mut self,
        _: &str,
        file: &str,
        _: &str,
        _: &[String],
    ) -> Result<(), String> {
        self.calls.push(format!("HEADER {file}"));
        if file == "second.csv" && matches!(self.failure, "missing" | "empty" | "bad-header") {
            return Err(format!("{}: {}", file, self.failure));
        }
        Ok(())
    }
    async fn statement(&mut self, sql: &str) -> Result<(), String> {
        self.calls.push(sql.into());
        let operation = if sql == "BEGIN TRANSACTION" {
            "begin"
        } else if sql == "COMMIT" {
            "commit"
        } else if sql == "ROLLBACK" {
            "rollback"
        } else if sql.starts_with("UPDATE ") {
            "update"
        } else if sql.starts_with("DELETE FROM \"DB\".\"PUBLIC\".\"TARGET\"") {
            "delete"
        } else if sql.starts_with("INSERT INTO ") {
            "insert"
        } else if sql.starts_with("DELETE FROM \"DB\".\"PUBLIC\".\"WORK\"") {
            "cleanup"
        } else {
            "other"
        };
        if operation == "rollback" && self.rollback_fails {
            return Err("rollback failed".into());
        }
        if self.failure == operation {
            return Err(format!("{operation} failed"));
        }
        match operation {
            "begin" => {
                self.old_target = Some(self.target_rows);
                self.old_values = Some(self.target_values.clone());
            }
            "delete" => {
                self.target_rows = 0;
                self.target_values.clear();
            }
            "insert" => {
                self.target_rows = self.work_rows;
                self.target_values = self.work_values.clone();
            }
            "rollback" => {
                self.target_rows = self.old_target.take().unwrap();
                self.work_rows = 0;
                self.target_values = self.old_values.take().unwrap();
                self.work_values.clear();
            }
            "commit" => {
                self.old_target = None;
                self.old_values = None;
            }
            "cleanup" => {
                self.work_rows = 0;
                self.work_values.clear();
            }
            _ => (),
        }
        Ok(())
    }
    async fn count(&mut self, sql: &str) -> Result<i64, String> {
        self.calls.push(sql.into());
        if sql == "SELECT CURRENT_TRANSACTION()" {
            self.transaction_checks += 1;
            if (self.failure == "transaction-before-delete" && self.transaction_checks == 2)
                || (self.failure == "transaction-before-commit" && self.transaction_checks == 3)
            {
                return Ok(456);
            }
            return Ok(123);
        }
        if sql.contains("\"TARGET\"") {
            Ok(if self.failure == "reconcile" {
                self.target_rows + 1
            } else {
                self.target_rows
            })
        } else if self.failure == "out-of-scope" && sql.contains(" WHERE ") {
            Ok(0)
        } else {
            Ok(self.work_rows)
        }
    }
    async fn copy(&mut self, sql: &str) -> Result<(CopyReport, String), String> {
        self.copy_count += 1;
        self.calls.push(format!("COPY {} {sql}", self.copy_count));
        assert!(sql.contains("PURGE = FALSE"));
        let (file, expected) = if self.copy_count == 1 {
            ("first.csv", 1)
        } else {
            ("second.csv", 2)
        };
        if (self.copy_count == 1 && self.failure == "first-copy-error")
            || (self.copy_count == 2 && self.failure == "copy-error")
        {
            return Err("copy failed".into());
        }
        let loaded = if self.copy_count == 2 && self.failure == "zero" {
            0
        } else {
            expected
        };
        self.work_rows += loaded as i64;
        self.work_values
            .extend((0..loaded).map(|index| format!("{file}-{index}")));
        let reported = if self.copy_count == 2 && self.failure == "wrong-file" {
            "wrong.csv"
        } else {
            file
        };
        let mut report = CopyReport::default();
        report.files.push(FileResult {
            file: format!("s3://bucket/runs/run123/{reported}"),
            status: if self.copy_count == 2 && self.failure == "partial" {
                "PARTIALLY_LOADED"
            } else {
                "LOADED"
            }
            .into(),
            rows_parsed: loaded,
            rows_loaded: loaded,
            errors_seen: u64::from(self.copy_count == 2 && self.failure == "rejected"),
            first_error: (self.copy_count == 2 && self.failure == "first-error")
                .then(|| "bad row".into()),
        });
        Ok((
            report,
            if self.copy_count == 2 && self.failure == "missing-id" {
                "".into()
            } else {
                format!("query{}", self.copy_count)
            },
        ))
    }
}

#[tokio::test]
async fn preflight_fails_before_begin_or_target_change() {
    let manifest = manifest();
    let plan = manifest.prepare().unwrap();
    for fault in ["missing", "empty", "bad-header"] {
        let mut db = Fake::new(fault);
        assert!(manifest.run_plan(&plan, &mut db).await.is_err(), "{fault}");
        assert_eq!(db.target_rows, 2);
        assert_eq!(db.target_values, ["old-A", "old-B"]);
        assert_eq!(db.calls, ["HEADER first.csv", "HEADER second.csv"]);
    }
}

#[tokio::test]
async fn failures_in_any_copy_or_update_leave_old_target() {
    let manifest = manifest();
    let plan = manifest.prepare().unwrap();
    for fault in [
        "first-copy-error",
        "copy-error",
        "zero",
        "wrong-file",
        "missing-id",
        "partial",
        "rejected",
        "first-error",
        "update",
        "out-of-scope",
        "transaction-before-delete",
        "transaction-before-commit",
        "delete",
        "insert",
        "reconcile",
        "cleanup",
    ] {
        let mut db = Fake::new(fault);
        let err = manifest.run_plan(&plan, &mut db).await.unwrap_err();
        assert_eq!(db.target_rows, 2, "{fault}: {err}");
        assert_eq!(db.target_values, ["old-A", "old-B"], "{fault}: {err}");
        assert_eq!(db.work_rows, 0, "{fault}: {err}");
        assert_eq!(db.calls.last().unwrap(), "ROLLBACK", "{fault}: {err}");
        if matches!(
            fault,
            "first-copy-error"
                | "copy-error"
                | "zero"
                | "wrong-file"
                | "missing-id"
                | "partial"
                | "rejected"
                | "first-error"
                | "update"
                | "out-of-scope"
                | "transaction-before-delete"
        ) {
            assert!(
                !db.calls
                    .iter()
                    .any(|sql| sql.starts_with("DELETE FROM \"DB\".\"PUBLIC\".\"TARGET\"")),
                "{fault}"
            );
        }
    }
}

#[tokio::test]
async fn successful_run_commits_once_and_failed_commit_is_unknown() {
    let manifest = manifest();
    let plan = manifest.prepare().unwrap();
    let mut db = Fake::new("");
    let output = manifest.run_plan(&plan, &mut db).await.unwrap();
    assert_eq!(db.target_rows, 3);
    assert_eq!(
        db.target_values,
        ["first.csv-0", "second.csv-0", "second.csv-1"]
    );
    assert_eq!(db.work_rows, 0);
    assert_eq!(db.calls.last().unwrap(), "COMMIT");
    assert!(output.contains("first.csv: 1 rows (query1)"));
    assert!(output.contains("second.csv: 2 rows (query2)"));
    let mut db = Fake::new("commit");
    let error = manifest.run_plan(&plan, &mut db).await.unwrap_err();
    assert!(error.contains("commit outcome unknown"));
    assert_eq!(db.calls.last().unwrap(), "COMMIT");
    assert!(!db.calls.iter().any(|call| call == "ROLLBACK"));
}

#[tokio::test]
async fn rollback_failure_preserves_original_error_and_does_not_claim_success() {
    let manifest = manifest();
    let plan = manifest.prepare().unwrap();
    let mut db = Fake::new("copy-error");
    db.rollback_fails = true;
    let error = manifest.run_plan(&plan, &mut db).await.unwrap_err();
    assert!(
        error.contains("COPY of second.csv failed") && error.contains("rollback failed"),
        "{error}"
    );
    assert!(!db.calls.iter().any(|sql| sql == "COMMIT"));
}

#[test]
fn invalid_manifest_is_rejected_before_connecting() {
    let mut manifest = manifest();
    manifest.files[1].rows = ExpectedRows::Fixed(0);
    assert!(manifest.prepare().is_err());
    manifest.files[1].rows = ExpectedRows::Fixed(2);
    manifest.files[1].name = manifest.files[0].name.clone();
    assert!(manifest.prepare().is_err());
    manifest.files[1].name = "second.csv".into();
    manifest.run_id = "old".into();
    assert!(manifest.prepare().is_err());
}

#[test]
fn resolves_manifest_values_before_validation_and_quotes_scope() {
    let mut manifest = manifest();
    manifest.files[0].name = "sales_${MONTH}.csv".into();
    manifest.scopes[0][0] = "${MONTH}".into();
    manifest
        .resolve(|value| Ok(value.replace("${MONTH}", "202604")))
        .unwrap();
    let plan = manifest.prepare().unwrap();
    assert!(plan.scope.contains("'202604'"));
    assert!(plan.statements[0].contains("sales_202604.csv"));
    manifest.files[0].name = "sales_${MONTH}.csv".into();
    assert!(manifest.resolve(|_| Err("missing MONTH".into())).is_err());
}

#[test]
fn expected_rows_variables_are_resolved_before_any_update() {
    let source = r#"
target = "DB.PUBLIC.TARGET"
stage = "@DB.PUBLIC.STAGE/runs/${RUN_ID}"
run-id = "${RUN_ID}"
header-format = "DB.PUBLIC.HEADER"
columns = ["MONTH", "VALUE"]
scope-columns = ["MONTH"]
scopes = [["${MONTH}"]]
[[files]]
name = "first.csv"
rows = "${ROWS}"
"#;
    validate_template(source).unwrap();
    let expand = |value: &str, count: &str| {
        Ok(value
            .replace("${RUN_ID}", "run123")
            .replace("${MONTH}", "202604")
            .replace("${ROWS}", count))
    };
    let mut good: Manifest = toml::from_str(source).unwrap();
    good.resolve(|s| expand(s, "3")).unwrap();
    assert_eq!(good.prepare().unwrap().expected, 3);
    for count in ["", "0", "-1", "1.5", "18446744073709551616"] {
        let mut bad: Manifest = toml::from_str(source).unwrap();
        assert!(bad.resolve(|s| expand(s, count)).is_err(), "{count:?}");
    }
    for value in ["${}", "${ROWS}x", "${ROWS-N}", "5"] {
        assert!(
            validate_template(&source.replace("${ROWS}", value)).is_err(),
            "{value:?}"
        );
    }
}
