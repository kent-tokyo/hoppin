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
