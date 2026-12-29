use super::*;

#[test]
fn locales() {
    let hu = ValueFormat::for_locale("hu-HU").unwrap();
    assert_eq!(hu.parse_number("1 234,56").as_deref(), Some("1234.56"));
    assert_eq!(
        hu.parse_date("2026.12.16.").unwrap().to_string(),
        "2026-12-16"
    );
    assert_eq!(hu.parse_date("16.12.2026"), None);
    let de = ValueFormat::for_locale("de").unwrap();
    assert_eq!(de.parse_number("1.234,56").as_deref(), Some("1234.56"));
    assert_eq!(
        de.parse_date("16.12.2026").unwrap().to_string(),
        "2026-12-16"
    );
    let us = ValueFormat::for_locale("en_US").unwrap();
    assert_eq!(us.parse_number("1,234.56").as_deref(), Some("1234.56"));
    assert_eq!(
        us.parse_date("12/16/2026").unwrap().to_string(),
        "2026-12-16"
    );
    let gb = ValueFormat::for_locale("en-GB").unwrap();
    assert_eq!(
        gb.parse_date("16/12/2026").unwrap().to_string(),
        "2026-12-16"
    );
    assert!(ValueFormat::for_locale("ja").unwrap().is_default());
    assert!(ValueFormat::for_locale("xx").is_err());
    assert_eq!(hu.to_string(), "decimal comma, dates ymd");
}

#[test]
fn coerce_in_format() {
    let hu = ValueFormat::for_locale("hu").unwrap();
    let dec = ColumnType::Decimal {
        precision: Some(12),
        scale: Some(2),
    };
    assert_eq!(
        hu.coerce(dec, "1 234,56").unwrap(),
        Value::Decimal("1234.56".into())
    );
    assert_eq!(
        hu.coerce(dec, "1.234").unwrap(),
        Value::Decimal("1234".into())
    );
    assert_eq!(
        hu.coerce(ColumnType::Integer, "12 500 Ft").unwrap(),
        Value::Int(12500)
    );
    // Never rounded: more decimals than the column keeps is an error.
    let err = hu.coerce(dec, "1,234").unwrap_err();
    assert!(err.contains("\"1,234\""), "{err}");
    // A decimal point is not a decimal mark in this format.
    assert!(hu.coerce(dec, "1234.56").is_err());
    assert!(hu.coerce(ColumnType::Integer, "1,5").is_err());
    assert_eq!(
        hu.coerce(ColumnType::Date, "2026. 12. 16.").unwrap(),
        Value::Date(Date::new(2026, 12, 16).unwrap())
    );
    let de = ValueFormat::for_locale("de").unwrap();
    assert_eq!(
        de.coerce(ColumnType::Date, "16.12.2026").unwrap(),
        Value::Date(Date::new(2026, 12, 16).unwrap())
    );
    assert!(matches!(
        de.coerce(ColumnType::Timestamp { fraction: None }, "16.12.2026 14:30")
            .unwrap(),
        Value::Timestamp(_)
    ));
    assert!(de.coerce(ColumnType::Date, "12/16/2026").is_err());
    assert_eq!(
        de.coerce(ColumnType::Other, "1.234,56").unwrap(),
        Value::Text("1.234,56".into())
    );
    // The default format is coerce itself.
    let d = ValueFormat::default();
    assert_eq!(
        d.coerce(dec, "1,234.5").unwrap(),
        coerce(dec, "1,234.5").unwrap()
    );
}
