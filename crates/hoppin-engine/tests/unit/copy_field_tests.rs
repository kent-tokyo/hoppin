use super::*;
use hoppin_core::data::{Field, Value};

#[test]
fn preserves_schema_and_nulls_and_rejects_mismatches() {
    let schema = Schema::new(vec![
        Field::new("source", DataType::String),
        Field::new("target", DataType::String),
        Field::new("amount", DataType::Integer),
    ]);
    let mut copy = CopyField::new("source".into(), "target".into());
    assert_eq!(copy.output_schema(&schema).unwrap(), schema);
    let Outcome::Keep(row) = copy
        .apply(Row {
            row: 3,
            values: vec![Value::Null, Value::Text("old".into()), Value::Int(7)],
        })
        .unwrap()
    else {
        panic!("copy did not keep row")
    };
    assert_eq!(row.values, vec![Value::Null, Value::Null, Value::Int(7)]);
    assert!(
        CopyField::new("source".into(), "amount".into())
            .output_schema(&schema)
            .is_err()
    );
    assert!(
        CopyField::new("missing".into(), "target".into())
            .output_schema(&schema)
            .is_err()
    );
    assert!(
        CopyField::new("source".into(), "missing".into())
            .output_schema(&schema)
            .is_err()
    );
}
#[test]
fn decimal_fields_with_different_metadata_are_same_hop_type() {
    let schema = Schema::new(vec![
        Field::new(
            "source",
            DataType::Decimal {
                precision: 38,
                scale: 6,
            },
        ),
        Field::new(
            "target",
            DataType::Decimal {
                precision: 12,
                scale: 2,
            },
        ),
    ]);
    let mut copy = CopyField::new("source".into(), "target".into());
    copy.output_schema(&schema).unwrap();
    let Outcome::Keep(row) = copy
        .apply(Row {
            row: 0,
            values: vec![Value::Decimal("123.456".into()), Value::Null],
        })
        .unwrap()
    else {
        panic!()
    };
    assert_eq!(row.values[1], Value::Decimal("123.456".into()));
}
