use super::*;

#[test]
fn url_parts() {
    let s = server("firebird://me:p%40ss@db:3051/var/lib/a.fdb").unwrap();
    assert_eq!(
        (s.host.as_str(), s.port, s.database.as_str()),
        ("db", 3051, "/var/lib/a.fdb")
    );
    assert_eq!(s.password, "p@ss");
    assert_eq!(
        server("firebird://h/C:/a.fdb").unwrap().database,
        "C:/a.fdb"
    );
    assert_eq!(
        server("firebird://h/employee").unwrap().database,
        "employee"
    );
    let e = server("firebird://me:secret@/x").unwrap_err();
    assert!(!e.contains("secret"), "{e}");
}

fn column(sql_type: u32, sub_type: i16, scale: i16) -> ColumnDesc {
    ColumnDesc {
        name: "c".into(),
        sql_type,
        sub_type,
        scale,
        ..ColumnDesc::default()
    }
}

#[test]
fn columns_have_the_types_of_their_numbers() {
    for (kind, scale, want) in [
        (SHORT, 0, DataType::Integer),
        (LONG, 0, DataType::Integer),
        (INT64, 0, DataType::Integer),
        (
            SHORT,
            -2,
            DataType::Decimal {
                precision: 5,
                scale: 2,
            },
        ),
        (
            INT128,
            -3,
            DataType::Decimal {
                precision: 38,
                scale: 3,
            },
        ),
        (DOUBLE, 0, DataType::Float),
        (DATE, 0, DataType::Date),
        (TIMESTAMP, 0, DataType::Timestamp),
        (BOOLEAN, 0, DataType::Boolean),
        (VARYING, 0, DataType::String),
    ] {
        assert_eq!(data_type(&column(kind, 0, scale)), want, "{kind} {scale}");
    }
}

#[test]
fn values_read_from_the_database() {
    let read = |kind: u32, v: SqlType| decode(&column(kind, 0, 0), v).unwrap();
    assert_eq!(read(VARYING, SqlType::Null), Value::Null);
    assert_eq!(read(LONG, SqlType::Integer(3)), Value::Int(3));
    assert_eq!(
        read(INT128, SqlType::Integer(3)),
        Value::Decimal("3".into())
    );
    assert_eq!(read(INT128, SqlType::Int128(4)), Value::Decimal("4".into()));
    assert_eq!(read(FLOAT, SqlType::Floating(0.5)), Value::Float(0.5));
    assert_eq!(read(DOUBLE, SqlType::Floating(0.25)), Value::Float(0.25));
    assert_eq!(read(BOOLEAN, SqlType::Boolean(true)), Value::Bool(true));
    assert_eq!(
        read(TEXT, SqlType::Text("a  ".into())),
        Value::Text("a".into())
    );
    assert_eq!(
        read(BLOB, SqlType::TextBlob("b".into())),
        Value::Text("b".into())
    );
    assert_eq!(
        read(BLOB, SqlType::Binary(vec![1, 255])),
        Value::Text("01ff".into())
    );
}

#[test]
fn values_are_refused_when_firebird_would_change_them() {
    let ok = |c: &ColumnDesc, v: Value| {
        let json = encode(c, &v).unwrap();
        param(c, json).unwrap()
    };
    let text = |t: &str| Value::Text(t.into());
    let number = column(LONG, 0, -2);
    ok(&number, text("+1.20"));
    ok(&number, text("1.2000"));
    ok(&column(LONG, 0, 0), text("5.000"));
    ok(&number, text(" "));
    ok(&number, Value::Null);
    ok(&column(DOUBLE, 0, 0), text("1.5"));
    ok(&column(BOOLEAN, 0, 0), text("1"));
    ok(&column(BOOLEAN, 0, 0), text("false"));
    ok(&column(DATE, 0, 0), text("2026-01-02"));
    ok(&column(TIMESTAMP, 0, 0), text("2026-01-02 03:04:05.1234"));
    ok(&column(TIMESTAMP, 0, 0), text("2026-01-02"));
    ok(&column(TIME, 0, 0), text("03:04:05.5"));
    ok(&column(VARYING, 0, 0), text("any"));
    ok(&column(BLOB, 1, 0), text("any"));
    ok(&column(BLOB, 0, 0), text("0aff"));
    ok(&column(VARYING, OCTETS, 0), text("0aff"));
    ok(&column(32756, 0, 0), text("12:00 +09:00"));
    for (c, v, part) in [
        (column(BLOB, 0, 0), "xyz", "not hexadecimal"),
        (number.clone(), "x", "not a number"),
        (number.clone(), "1.234", "more decimal places"),
        (column(DOUBLE, 0, 0), "inf", "not a number"),
        (column(BOOLEAN, 0, 0), "yes", "not true or false"),
        (column(DATE, 0, 0), "x", "not a date"),
        (column(TIMESTAMP, 0, 0), "x", "not a date and time"),
        (
            column(TIMESTAMP, 0, 0),
            "2026-01-02 03:04:05.12345",
            "finer",
        ),
        (column(TIME, 0, 0), "03:04:05.12345", "finer"),
    ] {
        let e = encode(&c, &text(v)).unwrap_err();
        assert!(e.contains(part), "{v}: {e}");
    }
    assert!(param(&number, serde_json::json!(1)).is_err());
}

#[test]
fn a_server_that_is_not_there_is_named() {
    for (url, part) in [
        ("firebird://me@127.0.0.1:1/x", "needs a password"),
        ("firebird://me:p@127.0.0.1:1/x", "cannot connect"),
    ] {
        let o = FirebirdOptions {
            url: url.into(),
            query: None,
            table: Some("t".into()),
        };
        let e = Source::open(&o).err().unwrap();
        assert!(e.contains(part), "{e}");
    }
}
