use super::*;

#[test]
fn decimals_stay_exact() {
    let v = Value::decimal("-0012345.6700").unwrap();
    assert_eq!(v.to_string(), "-0012345.6700");
    assert_eq!(
        v.data_type(),
        Some(DataType::Decimal {
            precision: 9,
            scale: 4
        })
    );
    assert_eq!(Value::decimal("+1.5"), Some(Value::Decimal("1.5".into())));
    for bad in ["1e5", "1,000", "1.", ".5", "", "-", "１２"] {
        assert_eq!(Value::decimal(bad), None, "{bad}");
    }
}

#[test]
fn display() {
    assert_eq!(Value::Null.to_string(), "");
    assert_eq!(
        Value::Date(Date::new(2026, 11, 4).unwrap()).to_string(),
        "2026-11-04"
    );
    assert_eq!(Value::Text("売上".into()).to_string(), "売上");
    assert_eq!(
        DataType::Decimal {
            precision: 12,
            scale: 2
        }
        .to_string(),
        "decimal(12,2)"
    );
}

#[test]
fn location_and_error() {
    let loc = Location::file("売上_202611.xlsx")
        .with_sheet("明細")
        .with_row(12)
        .with_column("金額");
    assert_eq!(
        loc.to_string(),
        "売上_202611.xlsx, sheet 明細, row 12, column 金額"
    );
    let e = DataError::new(loc, "not a number");
    assert!(e.to_string().ends_with("column 金額: not a number"));
    assert_eq!(DataError::new(Location::default(), "x").to_string(), "x");
}

#[test]
fn schema_lookup() {
    let s = Schema::new(vec![
        Field::new("年月", DataType::String),
        Field::new(
            "金額",
            DataType::Decimal {
                precision: 12,
                scale: 0,
            },
        ),
    ]);
    assert_eq!(s.index_of("金額"), Some(1));
    assert_eq!(s.names().collect::<Vec<_>>(), ["年月", "金額"]);
    let json = serde_json::to_string(&s.fields[1]).unwrap();
    assert_eq!(
        json,
        r#"{"name":"金額","type":"decimal","precision":12,"scale":0,"nullable":true}"#
    );
}
