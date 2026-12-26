use super::*;
use hoppin_core::date::Date;

fn t(ty: DataType, s: &str) -> Value {
    from_text(ty, Some(s.as_bytes().to_vec()))
}

#[test]
fn types() {
    assert_eq!(data_type(Dialect::Postgres, "INT8"), DataType::Integer);
    assert_eq!(
        data_type(Dialect::MySql, "BIGINT UNSIGNED"),
        DataType::Integer
    );
    assert!(matches!(
        data_type(Dialect::MariaDb, "DECIMAL"),
        DataType::Decimal { .. }
    ));
    assert_eq!(
        data_type(Dialect::Postgres, "TIMESTAMPTZ"),
        DataType::String
    );
    assert_eq!(data_type(Dialect::MySql, "VARCHAR"), DataType::String);
}

#[test]
fn values() {
    let dec = DataType::Decimal {
        precision: 38,
        scale: 0,
    };
    assert_eq!(from_text(DataType::String, None), Value::Null);
    assert_eq!(t(DataType::Boolean, "t"), Value::Bool(true));
    assert_eq!(t(DataType::Integer, "-5"), Value::Int(-5));
    assert_eq!(
        t(DataType::Integer, "18446744073709551615"),
        Value::Decimal("18446744073709551615".into())
    );
    assert_eq!(
        t(dec, "12345678901234567890.0100"),
        Value::Decimal("12345678901234567890.0100".into())
    );
    assert_eq!(t(dec, "NaN"), Value::Text("NaN".into()));
    assert_eq!(
        t(DataType::Date, "2026-11-04"),
        Value::Date(Date::new(2026, 11, 4).unwrap())
    );
    assert_eq!(
        t(DataType::Date, "0000-00-00"),
        Value::Text("0000-00-00".into())
    );
    assert!(matches!(
        t(DataType::Timestamp, "2026-11-04 09:30:00.250"),
        Value::Timestamp(ts) if ts.nanos == 250_000_000
    ));
    assert_eq!(t(DataType::String, "𠮷野家"), Value::Text("𠮷野家".into()));
    assert_eq!(
        from_text(DataType::String, Some(vec![0xff, 0x00])),
        Value::Text("0xFF00".into())
    );
}

#[test]
fn writing() {
    assert_eq!(to_mysql_text(&Value::Bool(true)).as_deref(), Some("1"));
    assert_eq!(to_mysql_text(&Value::Null), None);
    let row = [
        Value::Text("a\tb\\c\n".into()),
        Value::Null,
        Value::Int(-3),
        Value::Bool(true),
    ];
    let mut copy = Vec::new();
    copy_text_row(&row, &mut copy);
    assert_eq!(
        String::from_utf8(copy).unwrap(),
        "a\\tb\\\\c\\n\t\\N\t-3\ttrue\n"
    );
}
