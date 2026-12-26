use super::*;
use hoppin_core::data::Field;

#[test]
fn constants_preserve_schema_and_check_types() {
    let schema = Schema::new(vec![
        Field::new("amount", DataType::Integer),
        Field::new("code", DataType::String),
    ]);
    let mut set = SetConstant::new("amount".into(), Some("123".into()));
    assert_eq!(set.output_schema(&schema).unwrap(), schema);
    let Outcome::Keep(row) = set
        .apply(Row {
            row: 1,
            values: vec![Value::Null, Value::Text("x".into())],
        })
        .unwrap()
    else {
        panic!()
    };
    assert_eq!(row.values, vec![Value::Int(123), Value::Text("x".into())]);
    let mut empty = SetConstant::new("amount".into(), Some(String::new()));
    empty.output_schema(&schema).unwrap();
    let Outcome::Keep(row) = empty
        .apply(Row {
            row: 1,
            values: vec![Value::Int(1), Value::Null],
        })
        .unwrap()
    else {
        panic!()
    };
    assert_eq!(row.values[0], Value::Null);
    assert!(
        SetConstant::new("amount".into(), Some("invalid".into()))
            .output_schema(&schema)
            .is_err()
    );
    assert!(
        SetConstant::new("absent".into(), Some("1".into()))
            .output_schema(&schema)
            .is_err()
    );
    let mut text = SetConstant::new("code".into(), Some(String::new()));
    text.output_schema(&schema).unwrap();
    let Outcome::Keep(row) = text
        .apply(Row {
            row: 1,
            values: vec![Value::Null, Value::Null],
        })
        .unwrap()
    else {
        panic!()
    };
    assert_eq!(row.values[1], Value::Text(String::new()));
}
