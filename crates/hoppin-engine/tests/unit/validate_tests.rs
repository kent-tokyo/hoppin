use super::*;
use hoppin_core::data::Field;

fn t(s: &str) -> Value {
    if s.is_empty() {
        Value::Null
    } else {
        Value::Text(s.into())
    }
}

fn run(rules: Vec<Rule>, all: bool, rows: &[&[&str]]) -> Vec<Option<String>> {
    let schema = Schema::new(
        ["伝票", "金額", "区分", "日付"]
            .iter()
            .map(|n| Field::new(*n, DataType::String))
            .collect(),
    );
    let mut v = Validate::new(rules, all);
    v.output_schema(&schema).unwrap();
    rows.iter()
        .map(|r| {
            let row = Row {
                row: 1,
                values: r.iter().map(|s| t(s)).collect(),
            };
            match v.apply(row).unwrap() {
                Outcome::Keep(_) => None,
                Outcome::Reject { reason, .. } => Some(reason),
                _ => panic!(),
            }
        })
        .collect()
}

#[test]
fn forbidden_boundaries_are_literal_and_preserve_whitespace() {
    let rules = vec![Rule {
        column: "区分".into(),
        not_starts_with: Some("仮.".into()),
        not_ends_with: Some("[x]".into()),
        ..Rule::default()
    }];
    let result = run(
        rules,
        false,
        &[
            &["", "", "仮.費用", ""],
            &["", "", "売上[x]", ""],
            &["", "", "仮A費用", ""],
            &["", "", "売上", ""],
            &["", "", "", ""],
        ],
    );
    assert!(result[0].is_some());
    assert!(result[1].is_some());
    assert!(result[2..].iter().all(Option::is_none));
    let schema = Schema::new(vec![Field::new("key", DataType::String)]);
    let mut step = Validate::new(
        vec![Rule {
            column: "key".into(),
            not_starts_with: Some(" ".into()),
            ..Rule::default()
        }],
        false,
    );
    step.output_schema(&schema).unwrap();
    assert!(matches!(
        step.apply(Row {
            row: 1,
            values: vec![Value::Text(" ".into())]
        })
        .unwrap(),
        Outcome::Reject { .. }
    ));
    assert!(matches!(
        step.apply(Row {
            row: 2,
            values: vec![Value::Null]
        })
        .unwrap(),
        Outcome::Keep(_)
    ));
}

#[test]
fn only_null_honors_empty_string_but_not_whitespace() {
    let rule = Rule {
        column: "金額".into(),
        only_null: true,
        ..Rule::default()
    };
    let schema = Schema::new(vec![Field::new("金額", DataType::String)]);
    let mut validate = Validate::new(vec![rule.clone()], false);
    validate.output_schema(&schema).unwrap();
    let row = |v| Row {
        row: 1,
        values: vec![v],
    };
    for value in [Value::Null, Value::Text("".into())] {
        assert!(matches!(
            validate.apply(row(value)).unwrap(),
            Outcome::Keep(_)
        ));
    }
    for value in [
        Value::Text(" ".into()),
        Value::Text("42".into()),
        Value::Int(0),
    ] {
        assert!(matches!(
            validate.apply(row(value)).unwrap(),
            Outcome::Reject { .. }
        ));
    }
    let mut contradictory = Validate::new(
        vec![Rule {
            required: true,
            ..rule
        }],
        false,
    );
    contradictory.output_schema(&schema).unwrap();
    for value in [Value::Null, Value::Text(" ".into())] {
        assert!(matches!(
            contradictory.apply(row(value)).unwrap(),
            Outcome::Reject { .. }
        ));
    }
}

#[test]
fn own_message() {
    let rules = vec![Rule {
        column: "金額".into(),
        min: Some("0".into()),
        max: Some("100".into()),
        message: Some("金額は 0〜100".into()),
        ..Rule::default()
    }];
    let got = run(
        rules,
        true,
        &[
            &["", "50", "", ""],
            &["", "-1", "", ""],
            &["", "101", "", ""],
        ],
    );
    assert_eq!(
        got,
        [
            None,
            Some("金額は 0〜100".into()),
            Some("金額は 0〜100".into())
        ]
    );
}

#[test]
fn rules() {
    let rules = vec![
        Rule {
            column: "伝票".into(),
            required: true,
            pattern: Some(r"S-\d{4}".into()),
            ..Rule::default()
        },
        Rule {
            column: "金額".into(),
            min: Some("0".into()),
            max: Some("10,000".into()),
            ..Rule::default()
        },
        Rule {
            column: "区分".into(),
            allowed: vec!["通常".into(), "返品".into()],
            max_length: Some(2),
            ..Rule::default()
        },
        Rule {
            column: "日付".into(),
            ty: Some(DataType::Date),
            min: Some("2026-11-01".into()),
            ..Rule::default()
        },
    ];
    let got = run(
        rules.clone(),
        false,
        &[
            &["S-0001", "1,200", "通常", "2026/11/04"],
            &["", "1", "通常", ""],
            &["S-1", "1", "通常", ""],
            &["S-0002", "▲300", "通常", ""],
            &["S-0003", "12000", "返品", ""],
            &["S-0004", "abc", "", ""],
            &["S-0005", "", "サンプル", "2026/10/31"],
            &["S-0006", "", "", "2026/13/01"],
        ],
    );
    let want = [
        None,
        Some("伝票: is empty"),
        Some("伝票: `S-1` does not match S-\\d{4}"),
        Some("金額: `▲300` is less than 0"),
        Some("金額: `12000` is more than 10,000"),
        Some(
            "金額: `abc` cannot be compared with 0 (add `type` to the rule, for example type = \"decimal\")",
        ),
        Some("区分: `サンプル` is longer than 2 characters"),
        None,
    ];
    for (i, (g, w)) in got.iter().zip(want).enumerate() {
        if i == 7 {
            assert!(g.as_deref().unwrap().starts_with("日付: "), "{g:?}");
            continue;
        }
        assert_eq!(g.as_deref(), w, "row {i}");
    }
    let got = run(rules, true, &[&["", "-1", "x", "2026/10/31"]]);
    assert_eq!(
        got[0].as_deref(),
        Some(
            "伝票: is empty; 金額: `-1` is less than 0; 区分: `x` is not one of: 通常, 返品; 日付: `2026-10-31` is less than 2026-11-01"
        )
    );
}
