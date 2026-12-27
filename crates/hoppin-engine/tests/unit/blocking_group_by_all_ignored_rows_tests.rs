use super::*;
use crate::blocking::Aggregate;
fn schema() -> Schema {
    Schema::new(vec![
        Field::new("entity", DataType::String),
        Field::new("amount", DataType::Integer),
        Field::new("skip", DataType::Boolean),
    ])
}
#[test]
fn retains_ignored_rows_and_handles_groups_with_no_included_rows() {
    for memory in [None, Some(128)] {
        let mut step = GroupByAll::new(
            vec!["entity".into()],
            vec![
                ("total".into(), Aggregate::parse("sum(amount)").unwrap()),
                ("count".into(), Aggregate::parse("count()").unwrap()),
            ],
            memory,
            Some("line".into()),
        )
        .with_ignore_field(Some("skip".into()));
        let output = step.output_schema(&schema()).unwrap();
        assert_eq!(
            output.names().collect::<Vec<_>>(),
            ["entity", "amount", "skip", "total", "count", "line"]
        );
        for (entity, amount, skip) in [
            ("A", 100, Some(true)),
            ("A", 10, Some(false)),
            ("A", 20, None),
            ("B", 5, Some(true)),
            ("C", 7, Some(false)),
            ("A", 2, Some(true)),
        ] {
            let row = Row {
                row: 0,
                values: vec![
                    Value::Text(entity.into()),
                    Value::Int(amount),
                    skip.map_or(Value::Null, Value::Bool),
                ],
            };
            assert!(matches!(step.apply(row).unwrap(), Outcome::Hold));
        }
        let rows = step
            .finish()
            .unwrap()
            .map(|r| r.unwrap().values)
            .collect::<Vec<_>>();
        assert_eq!(rows.len(), 6);
        for (i, row) in rows.iter().enumerate() {
            let (sum, count, line) = match i {
                0..=2 => (Value::Int(30), 2, (i + 1) as i64),
                3 | 5 => (Value::Null, 0, 1),
                _ => (Value::Int(7), 1, 1),
            };
            assert_eq!(
                (&row[3], &row[4], &row[5]),
                (&sum, &Value::Int(count), &Value::Int(line)),
                "{i}"
            );
        }
    }
}
#[test]
fn rejects_non_boolean_fields_and_unsupported_aggregates() {
    let mut bad = GroupByAll::new(
        vec![],
        vec![("total".into(), Aggregate::parse("sum(amount)").unwrap())],
        None,
        None,
    )
    .with_ignore_field(Some("amount".into()));
    assert!(
        bad.output_schema(&schema())
            .unwrap_err()
            .to_string()
            .contains("boolean")
    );
    let mut distinct = GroupByAll::new(
        vec![],
        vec![(
            "d".into(),
            Aggregate::parse("count_distinct(amount)").unwrap(),
        )],
        None,
        None,
    )
    .with_ignore_field(Some("skip".into()));
    assert!(
        distinct
            .output_schema(&schema())
            .unwrap_err()
            .to_string()
            .contains("not supported")
    );
}
