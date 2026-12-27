//! Commands use the connection they are given. No Snowflake account is needed:
//! the named connection has no variables, so each command stops on it.

use std::process::Command;

const UNSET: &str = "HOPPIN_SNOWFLAKE_HOPPINTESTUNSET_";

fn fails_on_the_connection(args: &[&str]) {
    let out = Command::new(env!("CARGO_BIN_EXE_hoppin"))
        .args(args)
        .output()
        .unwrap();
    assert!(!out.status.success(), "{args:?}");
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains(UNSET), "{args:?}: {err}");
}

#[test]
fn commands_read_the_named_connection() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("sales_202611.csv");
    std::fs::write(&file, "YM,AMOUNT\n202611,100\n").unwrap();
    let file = file.to_str().unwrap();
    fails_on_the_connection(&[
        "replace",
        "--table",
        "DB.S.T",
        "--month-column",
        "YM",
        "--columns",
        "YM,AMOUNT",
        "--period",
        "202611",
        "--connection",
        "hoppintestunset",
        "--execute",
        file,
    ]);
    fails_on_the_connection(&[
        "snowflake-schema",
        "--table",
        "DB.S.T",
        "--column",
        "ID=NUMBER(38,0)",
        "--connection",
        "hoppintestunset",
    ]);
    fails_on_the_connection(&[
        "snowflake-copy",
        "--table",
        "DB.S.T",
        "--stage",
        "@DB.S.STAGE",
        "--format",
        "csv",
        "--connection",
        "hoppintestunset",
        "--execute",
    ]);
    fails_on_the_connection(&[
        "db",
        "export",
        "--url",
        "snowflake://hoppintestunset",
        "--table",
        "DB.S.T",
    ]);
}
