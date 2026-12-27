use super::*;
fn target(name: &str, key: &str, func: AggFn) -> PivotTarget {
    PivotTarget {
        name: name.into(),
        key: key.into(),
        value: "amount".into(),
        func,
    }
}
fn schema() -> Schema {
    Schema::new(vec![
        Field::new("entity", DataType::String),
        Field::new("memo", DataType::String),
        Field::new("month", DataType::String),
        Field::new("amount", DataType::Integer),
    ])
}
fn run(group: Vec<String>, memory: Option<usize>) -> Vec<Vec<Value>> {
    let mut pivot = Pivot::new(
        "month".into(),
        group,
        vec![
            target("sum_jan", "Jan", AggFn::Sum),
            target("count_jan", "Jan", AggFn::Count),
            target("count_feb", "Feb", AggFn::Count),
        ],
        memory,
    )
    .consecutive();
    let output = pivot.output_schema(&schema()).unwrap();
    assert_eq!(
        output.names().collect::<Vec<_>>(),
        ["entity", "memo", "sum_jan", "count_jan", "count_feb"]
    );
    for (entity, memo, amount) in [
        ("A", Some("first"), Some(10)),
        ("A", None, None),
        ("B", Some("b"), Some(3)),
        ("A", Some("last"), Some(1)),
    ] {
        let row = Row {
            row: 0,
            values: vec![
                Value::Text(entity.into()),
                memo.map_or(Value::Null, |s| Value::Text(s.into())),
                Value::Text("Jan".into()),
                amount.map_or(Value::Null, Value::Int),
            ],
        };
        assert!(matches!(pivot.apply(row).unwrap(), Outcome::Hold));
    }
    pivot.finish().unwrap().map(|r| r.unwrap().values).collect()
}
#[test]
fn preserves_runs_last_null_and_count_all_when_spilled() {
    for memory in [None, Some(128)] {
        let rows = run(vec!["entity".into()], memory);
        assert_eq!(
            rows,
            vec![
                vec![
                    Value::Text("A".into()),
                    Value::Null,
                    Value::Int(10),
                    Value::Int(2),
                    Value::Null
                ],
                vec![
                    Value::Text("B".into()),
                    Value::Text("b".into()),
                    Value::Int(3),
                    Value::Int(1),
                    Value::Null
                ],
                vec![
                    Value::Text("A".into()),
                    Value::Text("last".into()),
                    Value::Int(1),
                    Value::Int(1),
                    Value::Null
                ],
            ]
        );
    }
}
#[test]
fn last_matching_null_overwrites_but_other_keys_do_not() {
    let mut pivot = Pivot::new(
        "month".into(),
        vec!["entity".into()],
        vec![target("jan", "Jan", AggFn::Last)],
        Some(128),
    )
    .consecutive();
    pivot.output_schema(&schema()).unwrap();
    for (key, amount) in [("Jan", Some(1)), ("Jan", None), ("Feb", Some(20))] {
        pivot
            .apply(Row {
                row: 0,
                values: vec![
                    Value::Text("A".into()),
                    Value::Null,
                    Value::Text(key.into()),
                    amount.map_or(Value::Null, Value::Int),
                ],
            })
            .unwrap();
    }
    let row = pivot.finish().unwrap().next().unwrap().unwrap();
    assert_eq!(row.values[2], Value::Null);
    let mut empty = Pivot::new(
        "month".into(),
        vec![],
        vec![target("jan", "Jan", AggFn::Sum)],
        None,
    )
    .consecutive();
    empty.output_schema(&schema()).unwrap();
    assert_eq!(empty.finish().unwrap().count(), 0);
}

#[test]
fn no_group_fields_combines_all_rows_and_uses_last_record() {
    let rows = run(vec![], Some(128));
    assert_eq!(
        rows,
        vec![vec![
            Value::Text("A".into()),
            Value::Text("last".into()),
            Value::Int(14),
            Value::Int(4),
            Value::Null
        ]]
    );
}
