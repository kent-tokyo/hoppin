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
