use super::*;

#[test]
fn numbers_keep_their_scale() {
    assert_eq!(pad_scale("1234.5".into(), 2), "1234.50");
    assert_eq!(pad_scale("-5".into(), 2), "-5.00");
    assert_eq!(pad_scale("-.5".into(), 2), "-0.50");
    assert_eq!(pad_scale("0.01".into(), 2), "0.01");
    assert_eq!(pad_scale("7".into(), 0), "7");
    assert_eq!(pad_scale("abc".into(), 2), "abc");
}

#[test]
fn zoned_values_keep_their_offset() {
    let tidy = |z: Zone, t: &str| z.tidy(t);
    assert_eq!(
        tidy(Zone::Stored, "2026-12-26 17:00:00.500000000+09:00"),
        "2026-12-26 17:00:00.5+09:00"
    );
    assert_eq!(
        tidy(Zone::Stored, "2026-12-26 10:00:00.000000000-05:30"),
        "2026-12-26 10:00:00-05:30"
    );
    assert_eq!(
        tidy(Zone::Local, "2026-12-26 08:00:00.000000000"),
        "2026-12-26 08:00:00+00:00"
    );
    assert_eq!(
        Zone::of("TIMESTAMP(6) WITH LOCAL TIME ZONE"),
        Some(Zone::Local)
    );
    assert_eq!(Zone::of("TIMESTAMP(9) WITH TIME ZONE"), Some(Zone::Stored));
    assert_eq!(Zone::of("TIMESTAMP(6)"), None);
    assert_eq!(
        zoned_sql("SELECT a, b FROM t -- x", &[None, Some(Zone::Stored)]),
        "WITH \"hoppin_zoned\" (\"c0\", \"c1\") AS (SELECT a, b FROM t -- x\n) \
             SELECT \"c0\", TO_CHAR(\"c1\", 'YYYY-MM-DD HH24:MI:SS.FF9TZH:TZM') FROM \"hoppin_zoned\""
    );
}

#[test]
fn urls() {
    assert_eq!(
        parts("oracle://scott:p%40ss@db.example/ORCLPDB1").unwrap(),
        (
            "scott".into(),
            "p@ss".into(),
            "db.example:1521/ORCLPDB1".into()
        )
    );
    assert!(
        parts("oracle://db.example:1521/X")
            .unwrap_err()
            .0
            .contains("no user")
    );
    assert!(
        parts("oracle://u:p@db.example:1521")
            .unwrap_err()
            .0
            .contains("service")
    );
    assert_eq!(stored_name("sales"), "SALES");
    assert_eq!(stored_name("売上"), "売上");
    assert_eq!(stored_name("Sales"), "Sales");
}
