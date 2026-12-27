use super::*;

#[test]
fn decimals() {
    assert_eq!(decimal_text(123450, 2), "1234.50");
    assert_eq!(decimal_text(-5, 2), "-0.05");
    assert_eq!(decimal_text(7, 0), "7");
    assert_eq!(decimal_text(-123, 3), "-0.123");
}

#[test]
fn urls() {
    assert!(
        config("sqlserver://sa:p%40ss@db.example:1433/売上?trust_server_certificate=true").is_ok()
    );
    let e = config("sqlserver://db.example/x").unwrap_err().0;
    assert!(e.contains("no user"), "{e}");
    let e = config("sqlserver://sa:x@db:14x3/x").unwrap_err().0;
    assert!(e.contains("port"), "{e}");
    let e = config("sqlserver://sa:x@db/x?trust=1").unwrap_err().0;
    assert!(e.contains("unknown option `trust`"), "{e}");
    assert!(!e.contains(":x@"), "{e}");
}
