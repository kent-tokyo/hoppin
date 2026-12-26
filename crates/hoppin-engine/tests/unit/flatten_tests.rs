use super::*;
use hoppin_core::data::DataType;
fn make() -> Flatten {
    Flatten::new("value".into(), vec!["first".into(), "second".into()])
}
fn schema() -> Schema {
    Schema::new(vec![
        Field::new("id", DataType::Integer),
        Field::new("value", DataType::String),
        Field::new("tail", DataType::String),
    ])
}
fn row(id: i64, value: Value) -> Row {
    Row {
        row: id as u64,
        values: vec![Value::Int(id), value, Value::Text(format!("t{id}"))],
    }
}
#[test]
fn flatten_full_and_partial_groups_uses_last_row() {
    let mut f = make();
    let schema = f.output_schema(&schema()).unwrap();
    assert_eq!(
        schema.names().collect::<Vec<_>>(),
        ["id", "tail", "first", "second"]
    );
    assert!(matches!(
        f.apply(row(1, Value::Text("a".into()))).unwrap(),
        Outcome::Hold
    ));
    let Outcome::Keep(full) = f.apply(row(2, Value::Text("b".into()))).unwrap() else {
        panic!()
    };
    assert_eq!(
        full.values,
        [
            Value::Int(2),
            Value::Text("t2".into()),
            Value::Text("a".into()),
            Value::Text("b".into())
        ]
    );
    assert!(matches!(
        f.apply(row(3, Value::Null)).unwrap(),
        Outcome::Hold
    ));
    let partial = f.finish().unwrap().next().unwrap().unwrap();
    assert_eq!(
        partial.values,
        [
            Value::Int(3),
            Value::Text("t3".into()),
            Value::Null,
            Value::Null
        ]
    );
}
#[test]
fn empty_input_and_invalid_schema() {
    let mut f = make();
    f.output_schema(&schema()).unwrap();
    assert_eq!(f.finish().unwrap().count(), 0);
    assert!(
        Flatten::new("missing".into(), vec!["x".into()])
            .output_schema(&schema())
            .is_err()
    );
    assert!(
        Flatten::new("value".into(), vec![])
            .output_schema(&schema())
            .is_err()
    );
    assert!(
        Flatten::new("value".into(), vec!["id".into()])
            .output_schema(&schema())
            .is_err()
    );
    assert!(
        Flatten::new("value".into(), vec!["x".into(), "x".into()])
            .output_schema(&schema())
            .is_err()
    );
}
