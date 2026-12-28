use super::*;

#[test]
fn url_parts() {
    let s = server("cassandra://me:p%40ss@a,b:9043/ks").unwrap();
    assert_eq!(s.nodes, ["a:9042", "b:9043"]);
    assert_eq!(s.password.as_deref(), Some("p@ss"));
    assert_eq!(s.keyspace.as_deref(), Some("ks"));
    let e = server("cassandra://me:secret@/ks").unwrap_err();
    assert!(!e.contains("secret"), "{e}");
}

#[test]
fn decimals_keep_every_digit() {
    for text in [
        "0",
        "-0.05",
        "123456789012345678901234567890.123456789",
        "-7",
    ] {
        let (bytes, places) = exact(text).unwrap();
        assert_eq!(decimal_text(&bytes, places).unwrap(), text);
    }
    assert_eq!(decimal_text(&[5], -3).unwrap(), "5000");
}

#[test]
fn values_of_every_type_are_read() {
    use scylla::value::CqlDuration;
    let inner = || CqlValue::List(vec![CqlValue::Int(1)]);
    for (v, want) in [
        (CqlValue::Text("a".into()), Value::Text("a".into())),
        (CqlValue::Boolean(true), Value::Bool(true)),
        (CqlValue::Int(1), Value::Int(1)),
        (CqlValue::BigInt(2), Value::Int(2)),
        (CqlValue::SmallInt(3), Value::Int(3)),
        (CqlValue::TinyInt(4), Value::Int(4)),
        (CqlValue::Float(0.1), Value::Float(0.1)),
        (CqlValue::Double(0.5), Value::Float(0.5)),
        (CqlValue::Empty, Value::Null),
        (CqlValue::Blob(vec![1, 2]), Value::Text("0102".into())),
        (
            CqlValue::Varint(CqlVarint::from_signed_bytes_be(vec![255])),
            Value::Text("-1".into()),
        ),
        (
            CqlValue::Decimal(CqlDecimal::from_signed_be_bytes_and_exponent(vec![5], 1)),
            Value::Text("0.5".into()),
        ),
        (
            CqlValue::Time(CqlTime(3_661_500_000_000)),
            Value::Text("01:01:01.5".into()),
        ),
        (
            CqlValue::Uuid(uuid::Uuid::nil()),
            Value::Text("00000000-0000-0000-0000-000000000000".into()),
        ),
        (
            CqlValue::Inet("127.0.0.1".parse().unwrap()),
            Value::Text("127.0.0.1".into()),
        ),
        (
            CqlValue::Duration(CqlDuration {
                months: 1,
                days: 2,
                nanoseconds: 3,
            }),
            Value::Text("1mo2d3ns".into()),
        ),
        (inner(), Value::Text("[1]".into())),
        (
            CqlValue::Tuple(vec![Some(CqlValue::Int(1)), None]),
            Value::Text("[1,null]".into()),
        ),
        (
            CqlValue::Map(vec![(CqlValue::Int(1), CqlValue::Boolean(false))]),
            Value::Text(r#"{"1":false}"#.into()),
        ),
        (
            CqlValue::UserDefinedType {
                keyspace: "k".into(),
                name: "u".into(),
                fields: vec![("a".into(), Some(CqlValue::BigInt(1))), ("b".into(), None)],
            },
            Value::Text(r#"{"a":1,"b":null}"#.into()),
        ),
        (
            CqlValue::Set(vec![
                CqlValue::Date(CqlDate(1 << 31)),
                CqlValue::Timestamp(CqlTimestamp(0)),
                CqlValue::Float(0.5),
                CqlValue::Double(1.5),
                CqlValue::SmallInt(1),
                CqlValue::TinyInt(1),
            ]),
            Value::Text(r#"["1970-01-01","1970-01-01 00:00:00",0.5,1.5,1,1]"#.into()),
        ),
    ] {
        assert_eq!(value(v).unwrap(), want);
    }
    assert!(matches!(
        value(CqlValue::Date(CqlDate(1 << 31))),
        Ok(Value::Date(_))
    ));
    assert!(matches!(
        value(CqlValue::Timestamp(CqlTimestamp(1))),
        Ok(Value::Timestamp(_))
    ));
    assert!(date_of(i64::MAX).is_err());
    assert!(decimal_text(&[1], 20_000).is_err());
}

#[test]
fn text_is_written_as_the_column_type_or_refused() {
    let native = ColumnType::Native;
    for (n, text) in [
        (NativeType::Ascii, "a"),
        (NativeType::Boolean, "TRUE"),
        (NativeType::Boolean, "0"),
        (NativeType::Int, "1"),
        (NativeType::BigInt, "1"),
        (NativeType::SmallInt, "1"),
        (NativeType::TinyInt, "1"),
        (NativeType::Float, "1.5"),
        (NativeType::Double, "1.5"),
        (NativeType::Decimal, "-1.50"),
        (NativeType::Varint, "12"),
        (NativeType::Date, "2026-01-02"),
        (NativeType::Timestamp, "2026-01-02 03:04:05.123"),
        (NativeType::Timestamp, "2026-01-02"),
        (NativeType::Time, "03:04:05"),
        (NativeType::Uuid, "00000000-0000-0000-0000-000000000000"),
        (NativeType::Timeuuid, "00000000-0000-1000-8000-000000000000"),
        (NativeType::Inet, "::1"),
        (NativeType::Blob, "0aff"),
    ] {
        assert!(
            encode(&native(n.clone()), Some(text)).unwrap().is_some(),
            "{n:?}"
        );
    }
    for (n, text) in [
        (NativeType::Ascii, "é"),
        (NativeType::Boolean, "x"),
        (NativeType::Float, "inf"),
        (NativeType::Varint, "1.5"),
        (NativeType::Timestamp, "2026-01-02 03:04:05.1234567"),
        (NativeType::Blob, "xyz"),
        (NativeType::Counter, "1"),
    ] {
        let e = encode(&native(n), Some(text)).unwrap_err();
        assert!(e.contains("does not fit"), "{e}");
    }
    assert!(encode(&native(NativeType::Int), None).unwrap().is_none());
    assert!(
        encode(&native(NativeType::Int), Some(" "))
            .unwrap()
            .is_none()
    );

    let int = || Box::new(native(NativeType::Int));
    let collection = |typ| ColumnType::Collection { frozen: false, typ };
    for (t, text) in [
        (collection(CollectionType::List(int())), "[1,\"2\"]"),
        (collection(CollectionType::Set(int())), "[1]"),
        (
            collection(CollectionType::Map(
                Box::new(native(NativeType::Text)),
                int(),
            )),
            "{\"a\":1}",
        ),
        (
            ColumnType::Vector {
                typ: int(),
                dimensions: 1,
            },
            "[1]",
        ),
    ] {
        assert!(encode(&t, Some(text)).unwrap().is_some(), "{text}");
        assert!(encode(&t, Some("[null]")).is_err());
        assert!(!type_name(&t).is_empty());
        assert_eq!(data_type(&t), DataType::String);
    }
    for (n, want) in [
        (NativeType::Boolean, DataType::Boolean),
        (NativeType::Counter, DataType::Integer),
        (NativeType::Double, DataType::Float),
        (NativeType::Date, DataType::Date),
        (NativeType::Timestamp, DataType::Timestamp),
        (NativeType::Decimal, DataType::String),
    ] {
        assert_eq!(data_type(&native(n)), want);
    }
}

#[test]
fn a_server_that_is_not_there_is_named() {
    let o = CassandraOptions {
        url: "cassandras://u:p@127.0.0.1:1/ks".into(),
        query: None,
        table: Some("t".into()),
    };
    let e = Source::open(&o).err().unwrap();
    assert!(e.contains("cannot connect"), "{e}");
}
