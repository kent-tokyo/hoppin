use super::*;
use crate::date::Date;

fn dec(p: u32, s: u32) -> ColumnType {
    ColumnType::Decimal {
        precision: Some(p),
        scale: Some(s),
    }
}

#[test]
fn declared_types() {
    assert_eq!(ColumnType::from_declared("DECIMAL(16,2)"), dec(16, 2));
    assert_eq!(ColumnType::from_declared("numeric(10)"), dec(10, 0));
    assert_eq!(
        ColumnType::from_declared("NUMERIC"),
        ColumnType::Decimal {
            precision: None,
            scale: None
        }
    );
    assert_eq!(
        ColumnType::from_declared("bigint unsigned"),
        ColumnType::Integer
    );
    assert_eq!(ColumnType::from_declared("INTEGER"), ColumnType::Integer);
    assert_eq!(ColumnType::from_declared("double"), ColumnType::Float);
    assert_eq!(ColumnType::from_declared("DATE"), ColumnType::Date);
    assert_eq!(
        ColumnType::from_declared("datetime"),
        ColumnType::Timestamp { fraction: None }
    );
    for zoned in [
        "TIMESTAMP(6) WITH TIME ZONE",
        "TIMESTAMP(6) WITH LOCAL TIME ZONE",
    ] {
        assert_eq!(ColumnType::from_declared(zoned), ColumnType::Other);
    }
    let why = coerce(
        ColumnType::Timestamp { fraction: None },
        "2026-12-26 17:00:00.5+09:00",
    )
    .unwrap_err();
    assert!(why.contains("time zone offset"), "{why}");
    let why = coerce(ColumnType::Timestamp { fraction: None }, "2026-12-26").map(|_| ());
    assert_eq!(why, Ok(()));
    assert_eq!(
        ColumnType::from_declared("timestamp with time zone"),
        ColumnType::Other
    );
    assert_eq!(ColumnType::from_declared("VARCHAR(20)"), ColumnType::Other);
    assert_eq!(ColumnType::from_declared(""), ColumnType::Other);
    assert_eq!(ColumnType::from_declared("POINT"), ColumnType::Other);
}

#[test]
fn amounts() {
    let d = dec(16, 2);
    let ok = |raw: &str| match coerce(d, raw).unwrap() {
        Value::Decimal(s) => s,
        v => panic!("{v:?}"),
    };
    assert_eq!(ok("1,234.00"), "1234.00");
    assert_eq!(ok("▲234"), "-234");
    assert_eq!(ok("(1,000)"), "-1000");
    assert_eq!(ok("¥1,234"), "1234");
    assert_eq!(ok("1.500"), "1.50");
    assert_eq!(ok("-0.00"), "0.00");
    assert_eq!(ok("99999999999999.99"), "99999999999999.99");
    let err = |raw: &str| coerce(d, raw).unwrap_err();
    // Every digit counts: trailing zeros are dropped, nothing is rounded,
    // however many significant digits the value has.
    assert_eq!(ok("12345678901234.56"), "12345678901234.56");
    assert_eq!(ok("12345678901234.560"), "12345678901234.56");
    assert_eq!(ok("10000000000000.01"), "10000000000000.01");
    assert_eq!(ok("10000000000000.010"), "10000000000000.01");
    assert_eq!(ok("10000000000000.0100000"), "10000000000000.01");
    assert!(err("12345678901234.567").contains("would be rounded"));
    assert!(err("0.30000000000000004").contains("would be rounded"));
    assert!(err("1234.5600000000001").contains("would be rounded"));
    assert!(err("9.9999999999999999").contains("would be rounded"));
    // Unlimited precision keeps every digit.
    let any = ColumnType::Decimal {
        precision: None,
        scale: None,
    };
    assert_eq!(
        coerce(any, "12345678901234.5678901").unwrap(),
        Value::Decimal("12345678901234.5678901".into())
    );
    assert!(
        err("1.005").contains("would be rounded"),
        "{}",
        err("1.005")
    );
    assert!(err("123456789012345").contains("holds 14"));
    assert!(err("abc").contains("not a number"));
    assert!(err("1,23").contains("not a number"));
}

#[test]
fn integers_floats_dates() {
    assert_eq!(
        coerce(ColumnType::Integer, "1,234").unwrap(),
        Value::Int(1234)
    );
    assert_eq!(
        coerce(ColumnType::Integer, "▲5.00").unwrap(),
        Value::Int(-5)
    );
    assert!(coerce(ColumnType::Integer, "1.5").is_err());
    assert_eq!(
        coerce(ColumnType::Integer, "99999999999999999999").unwrap(),
        Value::Decimal("99999999999999999999".into())
    );
    assert_eq!(
        coerce(ColumnType::Float, "1e3").unwrap(),
        Value::Float(1000.0)
    );
    assert!(coerce(ColumnType::Float, "NaN").is_err());
    let day = Date::new(2026, 11, 4).unwrap();
    for raw in [
        "令和8年11月4日",
        "R8.11.4",
        "2026/11/04",
        "20261104",
        "2026-11-04 00:00:00",
    ] {
        assert_eq!(
            coerce(ColumnType::Date, raw).unwrap(),
            Value::Date(day),
            "{raw}"
        );
    }
    assert!(coerce(ColumnType::Date, "2026-11-04 09:30").is_err());
    assert!(coerce(ColumnType::Date, "11月").is_err());
    assert_eq!(
        coerce(ColumnType::Timestamp { fraction: None }, "令和8年11月4日")
            .unwrap()
            .to_string(),
        "2026-11-04 00:00:00"
    );
    assert_eq!(
        coerce(ColumnType::Other, "0001").unwrap(),
        Value::Text("0001".into())
    );
}

#[test]
fn canonical_and_binary_float() {
    assert_eq!(canonical("-0012.300"), "-12.3");
    assert_eq!(canonical("-0.00"), "0");
    assert_eq!(canonical("1234"), "1234");
    assert_eq!(canonical("+.50"), "0.5");
    assert!(check_binary_float("12345678901234.56").is_ok());
    assert!(check_binary_float("12345678901234.560").is_ok());
    assert!(check_binary_float("0.1").is_ok());
    assert!(check_binary_float("-1234.5").is_ok());
    assert!(check_binary_float("99999999999999.99").is_err());
    let e = check_binary_float("9007199254740993").unwrap_err();
    assert!(e.contains("9007199254740992"), "{e}");
    assert!(check_binary_float("12345678901234.5678").is_err());
}

#[test]
fn a_second_fraction_the_column_would_round_is_refused() {
    let at = |fraction, raw: &str| coerce(ColumnType::Timestamp { fraction }, raw);
    assert!(at(Some(6), "2026-12-31 23:59:59.1234560").is_ok());
    assert!(at(Some(0), "2026-12-31 23:59:59.000").is_ok());
    assert!(at(Some(0), "2026-12-31").is_ok());
    assert!(at(None, "2026-12-31 23:59:59.1234567").is_ok());
    let why = at(Some(6), "2026-12-31 23:59:59.1234567").unwrap_err();
    assert!(why.contains("would be rounded"), "{why}");
    assert!(at(Some(0), "2026-12-31 23:59:59.7").is_err());
    assert!(at(Some(3), "2026-12-31 23:59:59.0001").is_err());
}

#[test]
fn text_times_are_kept_as_written_unless_they_would_be_rounded() {
    let ty = ColumnType::TextTime { fraction: 3 };
    for raw in [
        "2026-12-31 23:59:59.700",
        "2026-12-31T23:59:59.1230000 +09:00",
        "2026-12-31 23:59",
        "2026/12/31",
        "31 Dec 2026 10:00:00.5",
    ] {
        assert_eq!(coerce(ty, raw), Ok(Value::Text(raw.into())), "{raw}");
    }
    for raw in ["2026-12-31 23:59:59.7001", "10:00:00.0005+09:00"] {
        assert!(coerce(ty, raw).unwrap_err().contains("rounded"), "{raw}");
    }
    let whole = ColumnType::TextTime { fraction: 0 };
    assert!(coerce(whole, "2026-12-31 23:59:59.7").is_err());
    assert!(coerce(whole, "2026-12-31 23:59:59.000").is_ok());
}
