//! The COPY statement: which formats, error policies and stages are
//! accepted, and how the result rows are read.

use hoppin_core::data::{Field, RecordSink, Row, Schema, Value};
use hoppin_snowflake::staged_copy::{
    CopyOptions, CopyReport, FileFormat, OnError, build_copy_sql, copy_sql,
};

#[test]
fn every_format_and_error_policy() {
    for (name, sql) in [
        ("csv", "CSV"),
        ("JSON", "JSON"),
        ("parquet", "PARQUET"),
        ("avro", "AVRO"),
        ("orc", "ORC"),
        ("xml", "XML"),
    ] {
        let format = FileFormat::parse(name).unwrap();
        let text = copy_sql("T", "@s", &[], format).unwrap();
        assert!(text.contains(&format!("TYPE = {sql}")), "{text}");
    }
    assert_eq!(FileFormat::parse("tsv"), None);

    for (name, sql) in [
        ("abort", "ABORT_STATEMENT"),
        ("continue", "CONTINUE"),
        ("skip-file", "SKIP_FILE"),
        ("skip-file-3", "SKIP_FILE_3"),
        ("skip-file-10%", "'SKIP_FILE_10%'"),
    ] {
        let options = CopyOptions {
            on_error: OnError::parse(name).unwrap(),
            ..CopyOptions::default()
        };
        let text = build_copy_sql("T", "@s", &[], FileFormat::Csv, options).unwrap();
        assert!(text.contains(&format!("ON_ERROR = {sql} ")), "{text}");
    }
    for bad in [
        "stop",
        "skip-file-0",
        "skip-file-x",
        "skip-file-101%",
        "skip-file-x%",
    ] {
        assert!(OnError::parse(bad).is_err(), "{bad}");
    }
}

#[test]
fn options_that_cannot_go_together() {
    let base = CopyOptions::default();
    let by_name = CopyOptions {
        match_by_name: true,
        ..base
    };
    let text = build_copy_sql("T", "@s", &[], FileFormat::Csv, by_name).unwrap();
    assert!(text.contains("MATCH_BY_COLUMN_NAME"), "{text}");
    let check = |format, options, want: &str| {
        let error = build_copy_sql("T", "@s", &[], format, options).unwrap_err();
        assert!(error.contains(want), "{error}");
    };
    check(FileFormat::Json, by_name, "requires CSV");
    let validate = CopyOptions {
        validate: true,
        ..base
    };
    check(
        FileFormat::Csv,
        CopyOptions {
            force: true,
            ..validate
        },
        "match-by-name or force",
    );
    check(
        FileFormat::Csv,
        CopyOptions {
            on_error: OnError::Continue,
            ..validate
        },
        "non-default on-error",
    );
    for on_error in [OnError::SkipCount(0), OnError::SkipPercent(200)] {
        check(
            FileFormat::Csv,
            CopyOptions { on_error, ..base },
            "threshold",
        );
    }
}

#[test]
fn stages_tables_and_files() {
    let sql = |table: &str, stage: &str, files: &[&str]| {
        let files: Vec<String> = files.iter().map(|f| f.to_string()).collect();
        copy_sql(table, stage, &files, FileFormat::Csv)
    };
    for (stage, location) in [
        ("@~/in/a", "FROM @~/in/a "),
        ("@%T", "FROM @%\"T\" "),
        ("@DB.S.%T", "FROM @\"DB\".\"S\".%\"T\" "),
        ("@DB.S.st/x", "FROM @\"DB\".\"S\".\"st\"/x "),
    ] {
        let text = sql("T", stage, &[]).unwrap();
        assert!(text.contains(location), "{text}");
    }
    for stage in ["s", "@s/a b", "@", "@%", "@a..b"] {
        assert!(sql("T", stage, &[]).is_err(), "{stage}");
    }
    assert!(sql("", "@s", &[]).unwrap_err().contains("table"));
    assert!(sql("T", "@s", &[""]).unwrap_err().contains("empty"));
    assert!(
        sql("T", "@s", &["a", "a"])
            .unwrap_err()
            .contains("duplicate")
    );
    let many: Vec<String> = (0..1001).map(|n| n.to_string()).collect();
    let error = copy_sql("T", "@s", &many, FileFormat::Csv).unwrap_err();
    assert!(error.contains("1000"), "{error}");
}

fn schema(names: &[&str]) -> Schema {
    Schema::new(
        names
            .iter()
            .map(|n| Field {
                name: n.to_string(),
                ty: hoppin_core::data::DataType::String,
                nullable: true,
            })
            .collect(),
    )
}

fn row(values: &[&str]) -> Row {
    Row {
        row: 1,
        values: values.iter().map(|v| Value::Text(v.to_string())).collect(),
    }
}

#[test]
fn result_rows() {
    let columns = [
        "FILE",
        "STATUS",
        "ROWS_PARSED",
        "ROWS_LOADED",
        "ERRORS_SEEN",
    ];
    let mut report = CopyReport::default();
    report.begin(&schema(&columns)).unwrap();
    assert_eq!(
        report.write(&row(&["a", "LOADED", "2", "2", "0"])).unwrap(),
        None
    );
    assert!(report.files[0].loaded());
    for (values, want) in [
        (["", "LOADED", "1", "1", "0"], "empty file or status"),
        (["a", "LOADED", "x", "1", "0"], "numeric counts"),
    ] {
        let message = report.write(&row(&values)).unwrap().unwrap();
        assert!(message.contains(want), "{message}");
    }
    report.finish().unwrap();

    // With nothing to load, Snowflake answers with one status column.
    report.begin(&schema(&["status"])).unwrap();
    assert_eq!(report.write(&row(&["0 files processed"])).unwrap(), None);
    assert_eq!(report.message.as_deref(), Some("0 files processed"));
    assert!(report.begin(&schema(&["file"])).is_err());
    assert!(report.begin(&schema(&["file", "FILE"])).is_err());
}
