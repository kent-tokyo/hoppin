use super::*;
use hoppin_core::data::Field;

#[test]
fn strict_dates_footers_years_and_schema_are_distinct() {
    let fields = Schema::new(vec![
        Field::new("label", DataType::String),
        Field::new("ymd", DataType::String),
    ]);
    let mut guard = HopYearGuard::new("ymd", "2024", &["合計".into()]).unwrap();
    guard.output_schema(&fields).unwrap();
    let row = |a: Value, b: Value| Row {
        row: 10,
        values: vec![a, b],
    };
    let text = |s: &str| Value::Text(s.into());
    for day in ["2024/02/29", "2024-12-31"] {
        assert!(
            matches!(
                guard.apply(row(text("item"), text(day))).unwrap(),
                Outcome::Keep(_)
            ),
            "{day}"
        );
    }
    for day in ["2023-12-31", "2025/01/01"] {
        assert_eq!(
            guard.apply(row(text("item"), text(day))).unwrap(),
            Outcome::Skip
        );
    }
    assert_eq!(
        guard.apply(row(text("合計"), Value::Null)).unwrap(),
        Outcome::Skip
    );
    assert_eq!(
        guard.apply(row(text("合計"), text(""))).unwrap(),
        Outcome::Skip
    );
    assert!(matches!(
        guard.apply(row(text("合計"), text("2024/02/29"))).unwrap(),
        Outcome::Keep(_)
    ));
    assert!(date("2000/02/29").is_some());
    assert!(date("1900/02/29").is_none());
    for day in [
        "2024/02/30",
        "2023/02/29",
        "2024/2/29",
        " 2024/02/29",
        "2024-02/29",
        "0000/01/01",
        "2024/13/01",
        "2024/01/00",
        "2024/01/01x",
        "２０２４/01/01",
        "",
    ] {
        assert!(guard.apply(row(text("item"), text(day))).is_err(), "{day}");
    }
    assert!(guard.apply(row(text("item"), Value::Null)).is_err());
    assert!(
        guard
            .apply(row(text("unknown footer"), Value::Null))
            .is_err()
    );
    assert!(guard.apply(row(text("合計"), text("bad"))).is_err());
    assert!(
        guard
            .apply(Row {
                row: 1,
                values: vec![Value::Null]
            })
            .is_err()
    );
    assert!(HopYearGuard::new("ymd", "2024x", &[]).is_err());
    assert!(HopYearGuard::new("ymd", "0000", &[]).is_err());
    let mut guard = HopYearGuard::new("ymd", "2024", &[]).unwrap();
    assert!(
        guard
            .output_schema(&Schema::new(vec![Field::new("ymd", DataType::Integer)]))
            .is_err()
    );
    assert!(
        guard
            .output_schema(&Schema::new(vec![Field::new("other", DataType::String)]))
            .is_err()
    );
}
