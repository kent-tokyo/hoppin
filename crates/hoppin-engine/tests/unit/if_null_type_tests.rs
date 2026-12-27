use super::*;
use hoppin_core::data::Field;
#[test]
fn replaces_only_selected_types_and_preserves_other_values() {
    let schema = Schema::new(vec![
        Field::new("entity", DataType::String),
        Field::new("amount", DataType::Integer),
        Field::new("ratio", DataType::Float),
        Field::new("active", DataType::Boolean),
    ]);
    let mut step = IfNullType::new(vec![
        ("String".into(), "?".into()),
        ("Integer".into(), "0".into()),
        ("Number".into(), "0.5".into()),
    ]);
    assert_eq!(step.output_schema(&schema).unwrap(), schema);
    let row = Row {
        row: 1,
        values: vec![
            Value::Text(String::new()),
            Value::Null,
            Value::Float(2.0),
            Value::Null,
        ],
    };
    let Outcome::Keep(row) = step.apply(row).unwrap() else {
        panic!()
    };
    assert_eq!(
        row.values,
        [
            Value::Text("?".into()),
            Value::Int(0),
            Value::Float(2.0),
            Value::Null
        ]
    );
}
#[test]
fn invalid_default_rejects_only_when_needed() {
    let schema = Schema::new(vec![Field::new("amount", DataType::Integer)]);
    let mut step = IfNullType::new(vec![("Integer".into(), "bad".into())]);
    step.output_schema(&schema).unwrap();
    assert!(matches!(
        step.apply(Row {
            row: 1,
            values: vec![Value::Int(2)]
        })
        .unwrap(),
        Outcome::Keep(_)
    ));
    assert!(
        matches!(step.apply(Row { row: 2, values: vec![Value::Null] }).unwrap(), Outcome::Reject { column: Some(name), .. } if name == "amount")
    );
}
