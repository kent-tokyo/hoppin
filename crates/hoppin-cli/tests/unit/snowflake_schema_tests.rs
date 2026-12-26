use super::*;
fn args(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}
#[test]
fn parse_validates_required_and_duplicate_options() {
    let p = parse(&args(&[
        "--table",
        "DB.S.T",
        "--column",
        "ID=NUMBER(38,0)",
        "--column",
        "名=VARCHAR(100)",
    ]))
    .unwrap();
    assert!(!p.execute);
    assert_eq!(p.columns.len(), 2);
    assert!(parse(&args(&["--table", "T"])).is_err());
    assert!(
        parse(&args(&[
            "--table", "T", "--table", "U", "--column", "ID=INT"
        ]))
        .is_err()
    );
    assert!(
        parse(&args(&[
            "--table", "T", "--column", "ID=INT", "--column", "ID=INT"
        ]))
        .is_err()
    );
    assert!(
        parse(&args(&[
            "--table",
            "T",
            "--column",
            "ID=VARCHAR(1);DROP TABLE X"
        ]))
        .is_err()
    );
}
