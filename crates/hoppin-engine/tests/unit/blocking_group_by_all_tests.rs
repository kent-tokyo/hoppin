use super::*;
fn schema() -> Schema {
    Schema::new(vec![
        Field::new("entity", DataType::String),
        Field::new("amount", DataType::Integer),
    ])
}
fn transform(memory: Option<usize>) -> GroupByAll {
    GroupByAll::new(
        vec!["entity".into()],
        vec![
            ("total".into(), Aggregate::parse("sum(amount)").unwrap()),
            ("count".into(), Aggregate::parse("count()").unwrap()),
        ],
        memory,
        Some("line".into()),
    )
}
#[test]
fn consecutive_groups_keep_details_and_numbers_even_when_spilled() {
    for memory in [None, Some(100)] {
        let mut g = transform(memory);
        let out = g.output_schema(&schema()).unwrap();
        assert_eq!(
            out.fields
                .iter()
                .map(|f| f.name.as_str())
                .collect::<Vec<_>>(),
            ["entity", "amount", "total", "count", "line"]
        );
        for (entity, amount) in [("A", 10), ("A", 20), ("B", 5), ("A", 1)] {
            assert!(matches!(
                g.apply(Row {
                    row: 0,
                    values: vec![Value::Text(entity.into()), Value::Int(amount)]
                })
                .unwrap(),
                Outcome::Hold
            ));
        }
        let rows = g
            .finish()
            .unwrap()
            .map(|r| {
                r.unwrap()
                    .values
                    .into_iter()
                    .map(|v| v.to_string())
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>();
        assert_eq!(
            rows,
            [
                ["A", "10", "30", "2", "1"],
                ["A", "20", "30", "2", "2"],
                ["B", "5", "5", "1", "1"],
                ["A", "1", "1", "1", "1"]
            ]
        );
    }
}
#[test]
fn empty_input_and_duplicate_names() {
    let mut g = transform(Some(10));
    g.output_schema(&schema()).unwrap();
    assert_eq!(g.finish().unwrap().count(), 0);
    let mut duplicate = GroupByAll::new(
        vec![],
        vec![("amount".into(), Aggregate::parse("sum(amount)").unwrap())],
        None,
        None,
    );
    assert!(duplicate.output_schema(&schema()).is_err());
}
#[test]
fn rejected_row_does_not_split_a_group() {
    let mut g = transform(Some(100));
    g.output_schema(&schema()).unwrap();
    for (entity, value) in [
        ("A", Value::Int(10)),
        ("B", Value::Text("bad".into())),
        ("A", Value::Int(20)),
    ] {
        let result = g
            .apply(Row {
                row: 0,
                values: vec![Value::Text(entity.into()), value],
            })
            .unwrap();
        if entity == "B" {
            assert!(matches!(result, Outcome::Reject { row, .. } if row.values.len() == 2));
        } else {
            assert!(matches!(result, Outcome::Hold));
        }
    }
    let rows = g
        .finish()
        .unwrap()
        .map(|r| r.unwrap().values)
        .collect::<Vec<_>>();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0][2].to_string(), "30");
    assert_eq!(rows[1][4], Value::Int(2));
}
