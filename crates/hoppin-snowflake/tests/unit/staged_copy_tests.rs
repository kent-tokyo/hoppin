use super::*;
#[test]
fn copy_report_rejects_duplicate_or_missing_result_columns() {
    use hoppin_core::data::{DataType, Field, RecordSink, Schema};
    let schema = |names: &[&str]| {
        Schema::new(
            names
                .iter()
                .map(|name| Field::new(*name, DataType::String))
                .collect(),
        )
    };
    let mut report = CopyReport::default();
    assert!(report.begin(&schema(&["status"])).is_ok());
    assert!(
        report
            .begin(&schema(&[
                "FILE",
                "STATUS",
                "ROWS_PARSED",
                "ROWS_LOADED",
                "ERRORS_SEEN",
                "FIRST_ERROR"
            ]))
            .is_ok()
    );
    assert!(
        report
            .begin(&schema(&["FILE", "STATUS", "ROWS_PARSED", "ROWS_LOADED"]))
            .is_err()
    );
    assert!(
        report
            .begin(&schema(&[
                "FILE",
                "file",
                "STATUS",
                "ROWS_PARSED",
                "ROWS_LOADED",
                "ERRORS_SEEN"
            ]))
            .is_err()
    );
    assert!(report.begin(&schema(&["STATUS", "status"])).is_err());
}

#[test]
fn copy_report_rejects_invalid_rows_and_partial_success() {
    use hoppin_core::data::{DataType, Field, RecordSink, Row, Schema, Value};
    let mut report = CopyReport::default();
    let fields = [
        "file",
        "status",
        "rows_parsed",
        "rows_loaded",
        "errors_seen",
        "first_error",
    ];
    report
        .begin(&Schema::new(
            fields
                .iter()
                .map(|name| Field::new(*name, DataType::String))
                .collect(),
        ))
        .unwrap();
    let row = |values: [&str; 6]| Row {
        row: 1,
        values: values
            .into_iter()
            .map(|value| Value::Text(value.into()))
            .collect(),
    };
    assert!(
        report
            .write(&row(["", "LOADED", "1", "1", "0", ""]))
            .unwrap()
            .is_some()
    );
    assert!(
        report
            .write(&row(["a", " ", "1", "1", "0", ""]))
            .unwrap()
            .is_some()
    );
    assert!(
        report
            .write(&row(["a", "LOADED", "1", "x", "0", ""]))
            .unwrap()
            .is_some()
    );
    report
        .write(&row(["a", "LOADED", "2", "1", "0", ""]))
        .unwrap();
    report
        .write(&row(["b", "LOADED", "1", "1", "0", "error"]))
        .unwrap();
    report
        .write(&row(["c", "LOADED", "1", "1", "0", ""]))
        .unwrap();
    assert!(!report.files[0].loaded());
    assert!(!report.files[1].loaded());
    assert!(report.files[2].loaded());
}

#[test]
fn copy_error_options_are_checked() {
    assert_eq!(
        OnError::parse("skip-file-15%").unwrap(),
        OnError::SkipPercent(15)
    );
    assert_eq!(
        OnError::parse("skip-file-12").unwrap(),
        OnError::SkipCount(12)
    );
    assert!(OnError::parse("skip-file-101%").is_err());
    assert!(OnError::parse("skip-file-0").is_err());
    assert!(OnError::parse("skip-file-1;DROP").is_err());
    let sql = copy_sql_with_options(
        "T",
        "@S",
        &[],
        FileFormat::Csv,
        OnError::SkipPercent(15),
        false,
    )
    .unwrap();
    assert!(sql.contains("ON_ERROR = 'SKIP_FILE_15%' PURGE = FALSE FORCE = FALSE"));
    let sql = copy_sql_with_options("T", "@S", &[], FileFormat::Csv, OnError::Abort, true).unwrap();
    assert!(sql.contains("VALIDATION_MODE = RETURN_ALL_ERRORS"));
    assert!(!sql.contains("ON_ERROR"));
}

#[test]
fn quotes_names_and_files_and_rejects_invalid_paths() {
    let sql = copy_sql(
        "DB.PUBLIC.売上",
        "@DB.PUBLIC.STAGE/sub-dir/",
        &["a'b.csv".into()],
        FileFormat::Csv,
    )
    .unwrap();
    assert!(sql.contains(
        "COPY INTO \"DB\".\"PUBLIC\".\"売上\" FROM @\"DB\".\"PUBLIC\".\"STAGE\"/sub-dir/"
    ));
    assert!(sql.contains("FILES = ('a''b.csv')"));
    assert!(sql.contains("PURGE = FALSE FORCE = FALSE"));
    assert!(copy_sql("T", "@STAGE/a;DROP", &[], FileFormat::Json).is_err());
    assert!(copy_sql("T", "stage", &[], FileFormat::Json).is_err());
    assert!(
        copy_sql("T", "@~", &[], FileFormat::Parquet)
            .unwrap()
            .contains("FROM @~")
    );
    assert!(
        copy_sql("T", "@DB.S.%T/path", &[], FileFormat::Csv)
            .unwrap()
            .contains("@\"DB\".\"S\".%\"T\"/path")
    );
    assert!(
        copy_sql("T", "@%S.T", &[], FileFormat::Avro)
            .unwrap()
            .contains("@\"S\".%\"T\"")
    );
}
