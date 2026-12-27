use super::*;
use hoppin_core::data::Field;

#[test]
fn status_decisions_are_ordered_and_validate_string_schema() {
    let cases = vec![
        ("`ym` is null".into(), "error".into()),
        ("`ym` is not null and `ym` = ''".into(), "skip".into()),
        (
            "`ym` is not null and `ym` = 'フッター'".into(),
            "skip".into(),
        ),
    ];
    let fields = vec!["ym".to_string()];
    let mut status = HopRowStatus::new(&cases, "continue", &fields).unwrap();
    let schema = Schema::new(vec![Field::new("ym", DataType::String)]);
    assert_eq!(status.output_schema(&schema).unwrap(), schema);
    let row = |value| Row {
        row: 7,
        values: vec![value],
    };
    assert!(status.apply(row(Value::Null)).is_err());
    assert_eq!(
        status.apply(row(Value::Text(String::new()))).unwrap(),
        Outcome::Skip
    );
    assert_eq!(
        status.apply(row(Value::Text("フッター".into()))).unwrap(),
        Outcome::Skip
    );
    assert!(matches!(
        status.apply(row(Value::Text("2024/02/29".into()))).unwrap(),
        Outcome::Keep(_)
    ));
    assert!(status.apply(row(Value::Int(0))).is_err());
    let mut status = HopRowStatus::new(&cases, "continue", &fields).unwrap();
    let numeric = Schema::new(vec![Field::new("ym", DataType::Integer)]);
    assert!(status.output_schema(&numeric).is_err());
    let missing = Schema::new(vec![Field::new("other", DataType::String)]);
    assert!(status.output_schema(&missing).is_err());
}
