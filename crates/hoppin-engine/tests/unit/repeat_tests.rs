use super::*;
use hoppin_core::data::{DataType, Field};

fn run(columns: Vec<RepeatColumn>, rows: &[[&str; 3]]) -> Vec<String> {
    let schema = Schema::new(
        ["id", "a", "b"]
            .iter()
            .map(|n| Field::new(*n, DataType::String))
            .collect(),
    );
    let mut r = Repeat::new(vec!["id".into()], columns).unwrap();
    r.output_schema(&schema).unwrap();
    rows.iter()
        .enumerate()
        .map(|(i, v)| {
            let row = Row {
                row: i as u64 + 1,
                values: v
                    .iter()
                    .map(|s| {
                        if s.is_empty() {
                            Value::Null
                        } else {
                            Value::Text(s.to_string())
                        }
                    })
                    .collect(),
            };
            match r.apply(row).unwrap() {
                Outcome::Keep(r) => r.values[3..]
                    .iter()
                    .map(|v| v.to_string())
                    .collect::<Vec<_>>()
                    .join(","),
                _ => unreachable!(),
            }
        })
        .collect()
}

#[test]
fn hop_indicator_definition_requires_both_fields() {
    let base = "[[steps]]\nname = \"repeat\"\ntype = \"repeat\"\n";
    for bad in [
        "columns = [{ from = \"x\", hop-indicator = \"flag\" }]",
        "columns = [{ from = \"x\", hop-value = \"A\" }]",
        "columns = [{ from = \"x\", hop-indicator = \"flag\", hop-value = \"A\", when = \"first\" }]",
    ] {
        assert!(crate::definition::parse(&format!("{base}{bad}\n")).is_err());
    }
}

#[test]
fn hop_indicator_initializes_every_group_and_rejects_missing_marker() {
    let schema = Schema::new(vec![
        Field::new("entity", DataType::String),
        Field::new("value", DataType::String),
        Field::new("marker", DataType::String),
    ]);
    let column = RepeatColumn {
        to: "out".into(),
        from: "value".into(),
        take: Take::HopWhen {
            indicator: "marker".into(),
            value: "A".into(),
        },
    };
    let mut repeat = Repeat::new(vec!["entity".into()], vec![column.clone()]).unwrap();
    repeat.output_schema(&schema).unwrap();
    for (entity, value, marker, expected) in [
        ("JP", "first", "B", "first"),
        ("JP", "ignored", "B", "first"),
        ("JP", "changed", "A", "changed"),
        ("US", "initial", "B", "initial"),
    ] {
        let row = Row {
            row: 1,
            values: vec![
                Value::Text(entity.into()),
                Value::Text(value.into()),
                Value::Text(marker.into()),
            ],
        };
        let Outcome::Keep(out) = repeat.apply(row).unwrap() else {
            panic!()
        };
        assert_eq!(out.values[3], Value::Text(expected.into()));
    }
    for marker in [Value::Null, Value::Text("".into())] {
        let row = Row {
            row: 1,
            values: vec![
                Value::Text("new".into()),
                Value::Text("value".into()),
                marker,
            ],
        };
        assert!(
            repeat
                .apply(row)
                .unwrap_err()
                .to_string()
                .contains("indicator")
        );
    }
    let invalid_schema = Schema::new(vec![
        Field::new("entity", DataType::String),
        Field::new("value", DataType::String),
        Field::new("marker", DataType::Integer),
    ]);
    assert!(
        Repeat::new(vec!["entity".into()], vec![column])
            .unwrap()
            .output_schema(&invalid_schema)
            .is_err()
    );
}

#[test]
fn fill_down_first_and_when() {
    let col = |to: &str, from: &str, take: Take| RepeatColumn {
        to: to.into(),
        from: from.into(),
        take,
    };
    let rows = [
        ["1", "x", "A"],
        ["1", "", "B"],
        ["1", "y", "B"],
        ["2", "", "A"],
    ];
    assert_eq!(
        run(vec![col("f", "a", Take::NotNull)], &rows),
        ["x", "x", "y", ""]
    );
    assert_eq!(
        run(vec![col("f", "a", Take::First)], &rows),
        ["x", "x", "x", ""]
    );
    assert_eq!(
        run(vec![col("f", "a", Take::When("b = 'B'".into()))], &rows),
        ["", "", "y", ""]
    );
}
