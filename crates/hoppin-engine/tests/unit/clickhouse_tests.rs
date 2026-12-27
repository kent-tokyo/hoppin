use super::*;

#[test]
fn only_reading_statements_are_seen_as_reading() {
    for q in [
        "SELECT 1",
        " -- a\n/* b */ (select 1)",
        "WITH t AS (SELECT 1) SELECT * FROM t",
    ] {
        assert!(reads_only(q), "{q}");
    }
    for q in [
        "INSERT INTO t VALUES (1)",
        "drop table t",
        "/* SELECT */ DELETE FROM t",
        "",
    ] {
        assert!(!reads_only(q), "{q}");
    }
}

#[test]
fn url_parts_and_password() {
    let s = server("clickhouse://u:p%40ss@h/db").unwrap();
    assert_eq!(s.base, "http://h:8123/");
    assert_eq!(s.password.as_deref(), Some("p@ss"));
    assert_eq!(s.database.as_deref(), Some("db"));
    assert_eq!(
        server("clickhouses://[::1]").unwrap().base,
        "https://[::1]:8443/"
    );
    let e = server("https://u:secret@h").unwrap_err();
    assert!(!e.contains("secret"), "{e}");
}

#[test]
fn values_that_clickhouse_would_change_are_errors() {
    let col = |t: &str| parse_column("c", t);
    let text = |s: &str| Value::Text(s.into());
    for (ty, v) in [
        ("Int8", "200"),
        ("UInt32", "-1"),
        ("Decimal(14, 2)", "1.005"),
        ("Date", "1969-12-31"),
        ("DateTime", "2026-01-01 00:00:00.5"),
        ("FixedString(4)", "abcde"),
        ("Int32", ""),
    ] {
        assert!(encode(&col(ty), &text(v)).is_err(), "{ty} {v}");
    }
    assert_eq!(encode(&col("Nullable(Int32)"), &text("")).unwrap(), "null");
    assert_eq!(encode(&col("String"), &text("")).unwrap(), "\"\"");
    assert_eq!(
        encode(
            &col("LowCardinality(Nullable(Decimal(9, 2)))"),
            &text("1,234.5")
        )
        .unwrap(),
        "\"1234.5\""
    );
    assert_eq!(
        encode(&col("Array(String)"), &text("[\"a\"]")).unwrap(),
        "[\"a\"]"
    );
}

#[test]
fn table_names_are_quoted() {
    assert_eq!(quote_table("db.ta`b"), "`db`.`ta\\`b`");
    assert_eq!(quote_name("a.b"), "`a.b`");
}
