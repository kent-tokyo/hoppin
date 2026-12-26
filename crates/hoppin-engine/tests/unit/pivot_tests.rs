use super::*;

fn t(s: &str) -> Value {
    Value::Text(s.into())
}

#[test]
fn pivots_and_unpivots() {
    let schema = Schema::new(vec![
        Field::new("顧客", DataType::String),
        Field::new("月", DataType::String),
        Field::new("金額", DataType::Integer),
    ]);
    let target = |n: &str, f| PivotTarget {
        name: n.into(),
        key: n.into(),
        value: "金額".into(),
        func: f,
    };
    let mut p = Pivot::new(
        "月".into(),
        Vec::new(),
        vec![target("4月", AggFn::Sum), target("5月", AggFn::Last)],
        None,
    );
    let out = p.output_schema(&schema).unwrap();
    let names: Vec<&str> = out.fields.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(names, ["顧客", "4月", "5月"]);
    for (c, m, v) in [
        ("B", "4月", 1),
        ("A", "4月", 2),
        ("A", "4月", 3),
        ("A", "5月", 4),
    ] {
        let row = Row {
            row: 1,
            values: vec![t(c), t(m), Value::Int(v)],
        };
        assert!(matches!(p.apply(row).unwrap(), Outcome::Hold));
    }
    let rows: Vec<Vec<Value>> = p.finish().unwrap().map(|r| r.unwrap().values).collect();
    assert_eq!(
        rows,
        [
            vec![t("A"), Value::Int(5), Value::Int(4)],
            vec![t("B"), Value::Int(1), Value::Null],
        ]
    );

    let wide = Schema::new(vec![
        Field::new("顧客", DataType::String),
        Field::new("4月", DataType::Integer),
        Field::new("5月", DataType::Integer),
    ]);
    let mut u = Unpivot::new(
        "月".into(),
        vec![
            ("4月".into(), "4月".into(), "金額".into()),
            ("5月".into(), "5月".into(), "金額".into()),
        ],
    );
    let out = u.output_schema(&wide).unwrap();
    let names: Vec<&str> = out.fields.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(names, ["顧客", "月", "金額"]);
    assert_eq!(out.fields[2].ty, DataType::Integer);
    let row = Row {
        row: 1,
        values: vec![t("A"), Value::Int(5), Value::Null],
    };
    let Outcome::Many(rows) = u.apply(row).unwrap() else {
        panic!("rows")
    };
    let rows: Vec<Vec<Value>> = rows.into_iter().map(|r| r.values).collect();
    assert_eq!(
        rows,
        [
            vec![t("A"), t("4月"), Value::Int(5)],
            vec![t("A"), t("5月"), Value::Null],
        ]
    );
}
