use std::process::Command;

#[test]
fn stage_copy_defaults_to_printing_sql() {
    let result = Command::new(env!("CARGO_BIN_EXE_hoppin"))
        .args([
            "snowflake-copy",
            "--table",
            "DB.PUBLIC.SALES",
            "--stage",
            "@DB.PUBLIC.STAGE/incoming/",
            "--format",
            "parquet",
            "--file",
            "part-1.parquet",
        ])
        .output()
        .unwrap();
    assert!(result.status.success());
    let output = String::from_utf8(result.stdout).unwrap();
    assert!(output.contains("COPY INTO \"DB\".\"PUBLIC\".\"SALES\""));
    assert!(output.contains("FILES = ('part-1.parquet')"));
    assert!(output.contains("TYPE = PARQUET"));
}

#[test]
fn stage_copy_rejects_invalid_paths_before_connecting() {
    let result = Command::new(env!("CARGO_BIN_EXE_hoppin"))
        .args([
            "snowflake-copy",
            "--table",
            "T",
            "--stage",
            "@S/x;DROP",
            "--format",
            "csv",
            "--execute",
        ])
        .output()
        .unwrap();
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("stage path"));
}

#[test]
fn validation_and_error_handling_options_are_checked() {
    let run = |extra: &[&str]| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_hoppin"));
        command.args([
            "snowflake-copy",
            "--table",
            "T",
            "--stage",
            "@S",
            "--format",
            "csv",
        ]);
        command.args(extra).output().unwrap()
    };
    let validate = run(&["--validate"]);
    assert!(validate.status.success());
    assert!(
        String::from_utf8_lossy(&validate.stdout).contains("VALIDATION_MODE = RETURN_ALL_ERRORS")
    );
    let percent = run(&["--on-error", "skip-file-15%"]);
    assert!(percent.status.success());
    assert!(String::from_utf8_lossy(&percent.stdout).contains("ON_ERROR = 'SKIP_FILE_15%'"));
    assert!(
        !run(&["--validate", "--on-error", "continue"])
            .status
            .success()
    );
    assert!(!run(&["--on-error", "skip-file-101%"]).status.success());
}

#[test]
fn duplicate_files_are_rejected_before_connecting() {
    let output = Command::new(env!("CARGO_BIN_EXE_hoppin"))
        .args([
            "snowflake-copy",
            "--table",
            "T",
            "--stage",
            "@S",
            "--format",
            "csv",
            "--file",
            "one.csv",
            "--file",
            "one.csv",
            "--execute",
        ])
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("duplicate file"));
}

#[test]
fn expected_rows_require_valid_complete_configuration_before_connecting() {
    let run = |extra: &[&str]| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_hoppin"));
        command.args([
            "snowflake-copy",
            "--table",
            "T",
            "--stage",
            "@S/p/",
            "--format",
            "csv",
        ]);
        command.args(extra).output().unwrap()
    };
    let valid = run(&[
        "--file",
        "a.csv",
        "--file",
        "b.csv",
        "--expected-rows",
        "a.csv=2",
        "--expected-rows",
        "b.csv=3",
    ]);
    assert!(
        valid.status.success(),
        "{}",
        String::from_utf8_lossy(&valid.stderr)
    );
    let cases: &[&[&str]] = &[
        &["--expected-rows", "a.csv=1", "--execute"],
        &["--file", "a.csv", "--expected-rows", "a.csv=0", "--execute"],
        &[
            "--file",
            "a.csv",
            "--file",
            "b.csv",
            "--expected-rows",
            "a.csv=1",
            "--execute",
        ],
        &["--file", "a.csv", "--expected-rows", "b.csv=1", "--execute"],
        &[
            "--file",
            "a.csv",
            "--expected-rows",
            "a.csv=1",
            "--expected-rows",
            "a.csv=1",
            "--execute",
        ],
        &[
            "--file",
            "a.csv",
            "--expected-rows",
            "a.csv=1",
            "--min-rows",
            "2",
            "--execute",
        ],
        &[
            "--file",
            "a.csv",
            "--expected-rows",
            "a.csv=1",
            "--validate",
            "--execute",
        ],
    ];
    for args in cases {
        let output = run(args);
        assert!(!output.status.success(), "{args:?}");
        assert!(
            String::from_utf8_lossy(&output.stderr).contains("--expected-rows"),
            "{args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}
