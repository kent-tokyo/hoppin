use super::*;
use hoppin_core::data::DataType;

fn t(s: &str) -> Value {
    Value::Text(s.into())
}

#[test]
fn quoted_column_names_round_trip() {
    for (expr, column, shift) in [
        ("lag(`売上, USD`)", "売上, USD", Shift::Lag(1)),
        ("lead(`a``b, c`, 2)", "a`b, c", Shift::Lead(2)),
        ("lag(`  gross  `, 3)", "  gross  ", Shift::Lag(3)),
    ] {
        let parsed = WindowFn::parse("x", expr).unwrap();
        assert_eq!(parsed.column, column);
        assert_eq!(parsed.shift, shift);
        assert_eq!(WindowFn::parse("x", &parsed.text()).unwrap(), parsed);
    }
    assert!(WindowFn::parse("x", "lag(`unclosed)").is_err());
    assert!(WindowFn::parse("x", "lag(`a`garbage)").is_err());
}

#[test]
fn lag_and_lead_within_groups() {
    let schema = Schema::new(vec![
        Field::new("顧客", DataType::String),
        Field::new("金額", DataType::Integer),
    ]);
    let f = |n: &str, s: &str| WindowFn::parse(n, s).unwrap();
    let mut w = Window::new(
        vec!["顧客".into()],
        vec![
            f("前", "lag(金額)"),
            f("次", "lead(金額)"),
            f("次々", "lead(金額, 2)"),
        ],
    );
    w.output_schema(&schema).unwrap();
    let mut rows = Vec::new();
    for (c, v) in [("A", 1), ("A", 2), ("A", 3), ("B", 4)] {
        let row = Row {
            row: 1,
            values: vec![t(c), Value::Int(v)],
        };
        match w.apply(row).unwrap() {
            Outcome::Keep(r) => rows.push(r.values),
            Outcome::Many(rs) => rows.extend(rs.into_iter().map(|r| r.values)),
            Outcome::Hold => {}
            _ => panic!("unexpected"),
        }
    }
    rows.extend(w.finish().unwrap().map(|r| r.unwrap().values));
    let i = Value::Int;
    let n = Value::Null;
    assert_eq!(
        rows,
        [
            vec![t("A"), i(1), n.clone(), i(2), i(3)],
            vec![t("A"), i(2), i(1), i(3), n.clone()],
            vec![t("A"), i(3), i(2), n.clone(), n.clone()],
            vec![t("B"), i(4), n.clone(), n.clone(), n.clone()],
        ]
    );
    assert!(
        WindowFn::parse("x", "lad(金額)")
            .unwrap_err()
            .contains("did you mean `lag`")
    );
    assert!(WindowFn::parse("x", "lag(金額, 0)").is_err());
}
