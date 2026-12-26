use super::*;

#[test]
fn decimals_stay_exact() {
    assert_eq!(exact_number("1650.5"), Some(1650.5));
    assert_eq!(exact_number("-0.000123"), Some(-0.000123));
    assert_eq!(exact_number("1234567890.12345"), Some(1234567890.12345));
    assert_eq!(exact_number("12345678901234567"), None);
    assert_eq!(
        variant(&Value::Int(9_007_199_254_740_993)),
        Ok(Variant::Str("9007199254740993".into()))
    );
    assert_eq!(
        variant(&Value::Int(123_456_789)),
        Ok(Variant::Integer(123_456_789))
    );
    assert_eq!(
        variant(&Value::Decimal("0.1234567890123456789".into())),
        Ok(Variant::Str("0.1234567890123456789".into()))
    );
}

#[test]
fn date_serials() {
    let d = |y, m, day| Date::new(y, m, day).unwrap();
    assert_eq!(serial(&d(1900, 3, 1)), Some(61));
    assert_eq!(serial(&d(1970, 1, 1)), Some(25_569));
    assert_eq!(serial(&d(2026, 11, 1)), Some(46_327));
    assert_eq!(serial(&d(1900, 2, 28)), None);
    let last = Timestamp {
        date: d(9999, 12, 31),
        hour: 23,
        minute: 59,
        second: 59,
        nanos: 999_999_999,
    };
    let Ok(Variant::Float(serial_number)) = variant(&Value::Timestamp(last)) else {
        panic!("a number cell");
    };
    assert!(crate::cell::serial_to_timestamp(serial_number, false).is_some());
    assert_eq!(
        variant(&Value::Date(d(1899, 12, 31))),
        Ok(Variant::Str("1899-12-31".into()))
    );
    let t = Timestamp {
        date: d(2026, 11, 1),
        hour: 12,
        minute: 0,
        second: 0,
        nanos: 0,
    };
    assert_eq!(variant(&Value::Timestamp(t)), Ok(Variant::Float(46_327.5)));
}

#[test]
fn names_and_widths() {
    assert_eq!(sheet_name("2026/11 [売上]"), "2026_11 _売上_");
    assert_eq!(sheet_name("'x'"), "x");
    assert_eq!(sheet_name(""), "Sheet1");
    assert_eq!(sheet_name(&"あ".repeat(40)).chars().count(), 31);
    assert_eq!(guess_language(["得意先", "数量"].into_iter()), None);
    assert_eq!(
        guess_language(["商品コード"].into_iter()),
        Some(LangHint::Ja)
    );
    assert_eq!(guess_language(["매출"].into_iter()), Some(LangHint::Ko));
    assert_eq!(column("得意先名", &DataType::String).width, Some(10.0));
    assert_eq!(column("d", &DataType::Timestamp).width, Some(21.0));
}
