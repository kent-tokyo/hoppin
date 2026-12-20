//! Group By keeps a group even if every aggregation row is ignored.
use super::{Aggregate, GroupBy};
use crate::transform::{Outcome, Transform};
use hoppin_core::data::{DataType, Field, Row, Schema, Value};

#[test]
fn ignored_rows_keep_empty_groups_and_survive_spilling() {
    let schema = Schema::new(vec![
        Field::new("entity", DataType::String),
        Field::new("amount", DataType::Integer),
        Field::new("skip", DataType::Boolean),
    ]);
    for memory in [None, Some(128)] {
        let mut group = GroupBy::new(
            vec!["entity".into()],
            vec![
                ("total".into(), Aggregate::parse("sum(amount)").unwrap()),
                ("n".into(), Aggregate::parse("count()").unwrap()),
            ],
            memory,
        )
        .with_ignore_field(Some("skip".into()));
        group.output_schema(&schema).unwrap();
        let rows = [
            (
                "A",
                Value::Text("ignored bad number".into()),
                Value::Bool(true),
            ),
            ("B", Value::Int(10), Value::Bool(false)),
            ("B", Value::Int(999), Value::Bool(true)),
            ("B", Value::Int(20), Value::Null),
            ("C", Value::Int(1), Value::Bool(true)),
        ];
        for (entity, amount, flag) in rows {
            assert!(matches!(
                group
                    .apply(Row {
                        row: 1,
                        values: vec![Value::Text(entity.into()), amount, flag]
                    })
                    .unwrap(),
                Outcome::Hold
            ));
        }
        let result: Vec<Vec<Value>> = group.finish().unwrap().map(|r| r.unwrap().values).collect();
        assert_eq!(
            result,
            vec![
                vec![Value::Text("A".into()), Value::Null, Value::Int(0)],
                vec![Value::Text("B".into()), Value::Int(30), Value::Int(2)],
                vec![Value::Text("C".into()), Value::Null, Value::Int(0)]
            ]
        );
    }
    let mut invalid = GroupBy::new(
        vec![],
        vec![(
            "n".into(),
            Aggregate::parse("count_distinct(amount)").unwrap(),
        )],
        None,
    )
    .with_ignore_field(Some("skip".into()));
    assert!(
        invalid
            .output_schema(&schema)
            .unwrap_err()
            .to_string()
            .contains("not supported")
    );
    let mut invalid = GroupBy::new(vec![], vec![], None).with_ignore_field(Some("entity".into()));
    assert!(
        invalid
            .output_schema(&schema)
            .unwrap_err()
            .to_string()
            .contains("boolean")
    );
}
