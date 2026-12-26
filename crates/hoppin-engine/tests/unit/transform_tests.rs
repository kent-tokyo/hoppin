use super::*;

/// A column cleaned in place is skipped when there is nothing to clean:
/// the same as writing the cleaned text into a second column.
#[test]
fn cleaning_a_column_in_place_matches_cleaning_a_copy() {
    let clean = |c: &str| {
        format!(
            r#"regex_replace(replace(hop_empty_to_null({c}), ",", ''), "^([+-]?)0+([0-9])", "$1$2")"#
        )
    };
    let run = |target: &str, v: Value| {
        let schema = Schema::new(vec![Field::new("n", DataType::String)]);
        let mut step = Calc::new(vec![(target.to_string(), clean("n"))]).unwrap();
        let out = step.output_schema(&schema).unwrap();
        let Ok(Outcome::Keep(row)) = step.apply(Row {
            row: 1,
            values: vec![v],
        }) else {
            panic!("not kept");
        };
        (
            row.values.last().unwrap().clone(),
            out.fields.last().unwrap().ty,
        )
    };
    for text in [
        "0",
        "7",
        "10",
        "-5",
        "+5",
        "00",
        "007",
        "-007",
        "+0",
        "0.5",
        "1,234",
        "0,001",
        ",",
        "",
        " 012",
        "a00",
        "１２３",
    ] {
        let v = Value::Text(text.into());
        assert_eq!(run("n", v.clone()), run("copy", v), "{text:?}");
    }
    assert_eq!(run("n", Value::Null), run("copy", Value::Null));
}

#[test]
fn file_exists_rejects_nonlocal_and_unresolved_paths() {
    let schema = Schema::new(vec![Field::new("path", DataType::String)]);
    let mut step = FileExists::new(
        "path".into(),
        "exists".into(),
        Some("kind".into()),
        std::env::temp_dir(),
    );
    let output = step.output_schema(&schema).unwrap();
    assert_eq!(
        output.names().collect::<Vec<_>>(),
        ["path", "exists", "kind"]
    );
    for value in ["sftp://host/file", "zip:file.zip!/item", "${UNKNOWN}/file"] {
        let row = Row {
            row: 1,
            values: vec![Value::Text(value.into())],
        };
        assert!(
            matches!(step.apply(row).unwrap(), Outcome::Reject { .. }),
            "{value}"
        );
    }
    assert!(matches!(
        step.apply(Row {
            row: 1,
            values: vec![Value::Int(12)]
        })
        .unwrap(),
        Outcome::Reject { .. }
    ));
    let null = Row {
        row: 2,
        values: vec![Value::Null],
    };
    assert_eq!(
        step.apply(null).unwrap(),
        Outcome::Keep(Row {
            row: 2,
            values: vec![Value::Null, Value::Bool(false), Value::Null]
        })
    );
    let mut duplicate = FileExists::new("path".into(), "path".into(), None, std::env::temp_dir());
    assert!(duplicate.output_schema(&schema).is_err());
}

#[test]
fn csv_fields_match_headers_then_remaining_positions() {
    let schema = Schema::new(
        ["other", "code", "extra", "city"]
            .into_iter()
            .map(|n| Field::new(n, DataType::String))
            .collect(),
    );
    let mut t = CsvFields::new(
        vec![
            "city".into(),
            "code".into(),
            "fallback".into(),
            "missing".into(),
        ],
        true,
    );
    let output = t.output_schema(&schema).unwrap();
    assert_eq!(
        output.names().collect::<Vec<_>>(),
        ["city", "code", "fallback", "missing"]
    );
    let row = Row {
        row: 1,
        values: ["x", "12", "y", "Tokyo"]
            .into_iter()
            .map(|v| Value::Text(v.into()))
            .collect(),
    };
    assert_eq!(
        t.apply(row).unwrap(),
        Outcome::Keep(Row {
            row: 1,
            values: ["Tokyo", "12", "x", "y"]
                .into_iter()
                .map(|v| Value::Text(v.into()))
                .collect()
        })
    );
    let mut positional = CsvFields::new(vec!["a".into(), "b".into(), "c".into()], false);
    positional
        .output_schema(&Schema::new(vec![Field::new("x", DataType::String)]))
        .unwrap();
    assert_eq!(
        positional
            .apply(Row {
                row: 1,
                values: vec![Value::Text("v".into())]
            })
            .unwrap(),
        Outcome::Keep(Row {
            row: 1,
            values: vec![Value::Text("v".into()), Value::Null, Value::Null]
        })
    );
}

#[test]
fn split_with_enclosure() {
    assert_eq!(
        split_enclosed(r#"hi,"hello, world","hey""#, ",", '"'),
        ["hi", "hello, world", "hey"]
    );
    assert_eq!(
        split_enclosed(r#""say ""hi""";x"#, ";", '"'),
        [r#"say "hi""#, "x"]
    );
    assert_eq!(split_enclosed("a||b", "||", '\''), ["a", "b"]);
    assert_eq!(split_enclosed("", ",", '"'), [""]);
}

fn t(s: &str) -> Value {
    Value::Text(s.into())
}

fn dec7() -> DataType {
    DataType::Decimal {
        precision: 7,
        scale: 2,
    }
}

#[test]
fn if_null_converts_to_the_column_type() {
    let schema = Schema::new(vec![
        Field::new("数量", DataType::Integer),
        Field::new("備考", DataType::String),
    ]);
    let mut f = IfNull::new(vec![("数量".into(), "0".into())], Some("なし".into()));
    f.output_schema(&schema).unwrap();
    let row = Row {
        row: 1,
        values: vec![Value::Null, t("")],
    };
    assert_eq!(
        f.apply(row).unwrap(),
        Outcome::Keep(Row {
            row: 1,
            values: vec![Value::Int(0), t("なし")],
        })
    );
    let mut bad = IfNull::new(vec![("数量".into(), "なし".into())], None);
    let e = bad.output_schema(&schema).unwrap_err().to_string();
    assert!(
        e.contains("column `数量` is integer: the value for NULL `なし` is not a valid integer"),
        "{e}"
    );
}

#[test]
fn map_values() {
    let schema = Schema::new(vec![Field::new("区分", DataType::String)]);
    let rows = |m: &mut MapValues| -> Vec<Vec<Value>> {
        m.output_schema(&schema).unwrap();
        [t("A"), t("C"), Value::Null]
            .into_iter()
            .map(|v| {
                match m
                    .apply(Row {
                        row: 1,
                        values: vec![v],
                    })
                    .unwrap()
                {
                    Outcome::Keep(r) => r.values,
                    o => panic!("{o:?}"),
                }
            })
            .collect()
    };
    let table = vec![
        ("A".to_string(), "法人".to_string()),
        ("".into(), "不明".into()),
    ];
    let mut m = MapValues::new("区分".into(), None, table.clone(), None);
    assert_eq!(
        rows(&mut m),
        [vec![t("法人")], vec![t("C")], vec![t("不明")]]
    );
    let mut m = MapValues::new(
        "区分".into(),
        Some("名".into()),
        table,
        Some("その他".into()),
    );
    assert_eq!(
        rows(&mut m),
        [
            vec![t("A"), t("法人")],
            vec![t("C"), t("その他")],
            vec![Value::Null, t("不明")]
        ]
    );
}

#[test]
fn casts() {
    let dec = DataType::Decimal {
        precision: 5,
        scale: 2,
    };
    assert_eq!(cast(&t("123.45"), dec), Ok(Value::Decimal("123.45".into())));
    assert!(
        cast(&t("123.456"), dec)
            .unwrap_err()
            .contains("no rounding")
    );
    assert!(cast(&t("1234.5"), dec).unwrap_err().contains("too large"));
    assert_eq!(cast(&t(" 42 "), DataType::Integer), Ok(Value::Int(42)));
    assert_eq!(cast(&t("▲1,234"), DataType::Integer), Ok(Value::Int(-1234)));
    assert_eq!(
        cast(&t("(1,234.50)"), dec7()),
        Ok(Value::Decimal("-1234.50".into()))
    );
    assert!(cast(&t("007"), DataType::Integer).is_err());
    assert!(cast(&t("１２"), DataType::Integer).is_err());
    assert_eq!(cast(&t("0"), DataType::Boolean), Ok(Value::Bool(false)));
    assert_eq!(
        cast(&t("R8.11.4"), DataType::Date),
        Ok(Value::Date(
            hoppin_core::date::Date::new(2026, 11, 4).unwrap()
        ))
    );
    assert_eq!(
        cast(&t("2026/11/04"), DataType::Timestamp)
            .unwrap()
            .to_string(),
        "2026-11-04 00:00:00"
    );
    assert_eq!(cast(&Value::Null, DataType::Integer), Ok(Value::Null));
    assert_eq!(cast(&Value::Int(7), DataType::String), Ok(t("7")));
}

#[test]
fn rename_and_normalize() {
    let schema = Schema::new(vec![Field::new("ｺｰﾄﾞ", DataType::String)]);
    let mut r = Rename::new([("ｺｰﾄﾞ", "コード")]);
    assert_eq!(r.output_schema(&schema).unwrap().fields[0].name, "コード");
    let mut n = NormalizeWidth::all();
    n.output_schema(&schema).unwrap();
    let out = n
        .apply(Row {
            row: 1,
            values: vec![t("Ａ－００１ｶﾞ")],
        })
        .unwrap();
    assert_eq!(
        out,
        Outcome::Keep(Row {
            row: 1,
            values: vec![t("A-001ガ")]
        })
    );
}

#[test]
fn clone_rows_handles_counts_and_invalid_input() {
    let schema = Schema::new(vec![Field::new("count", DataType::Integer)]);
    let mut step = CloneRows::new(
        0,
        Some("count".into()),
        Some("copy".into()),
        Some("index".into()),
    );
    let out = step.output_schema(&schema).unwrap();
    assert_eq!(out.names().collect::<Vec<_>>(), ["count", "copy", "index"]);
    let row = |value| Row {
        row: 1,
        values: vec![value],
    };
    for (value, expected) in [
        (Value::Int(2), 3),
        (Value::Int(0), 1),
        (Value::Int(-2), 1),
        (Value::Float(1.5), 3),
        (Value::Decimal("2.9".into()), 3),
        (Value::Bool(true), 2),
    ] {
        let Outcome::Clones {
            row,
            count,
            flag,
            number,
        } = step.apply(row(value)).unwrap()
        else {
            panic!("expected rows")
        };
        let rows: Vec<Row> = clone_rows(row, count, flag, number).collect();
        assert_eq!(rows.len(), expected);
        assert_eq!(&rows[0].values[1..], &[Value::Bool(false), Value::Int(0)]);
        if expected > 1 {
            assert_eq!(&rows[1].values[1..], &[Value::Bool(true), Value::Int(1)]);
        }
    }
    assert!(matches!(
        step.apply(row(Value::Null)).unwrap(),
        Outcome::Reject { .. }
    ));
    assert!(matches!(
        step.apply(row(Value::Text("bad".into()))).unwrap(),
        Outcome::Reject { .. }
    ));
    let mut large = CloneRows::new(
        1_000_000_000,
        None,
        Some("copy".into()),
        Some("index".into()),
    );
    large.output_schema(&schema).unwrap();
    let Outcome::Clones {
        row,
        count,
        flag,
        number,
    } = large.apply(row(Value::Int(1))).unwrap()
    else {
        panic!("expected lazy clones");
    };
    let first: Vec<Row> = clone_rows(row, count, flag, number).take(3).collect();
    assert_eq!(first.len(), 3);
    assert_eq!(first[2].values[2], Value::Int(2));
    let mut duplicate = CloneRows::new(1, None, Some("count".into()), None);
    assert!(duplicate.output_schema(&schema).is_err());
}

#[test]
fn duplicate_constant_column() {
    let schema = Schema::new(vec![Field::new("年月", DataType::String)]);
    assert!(
        AddConstant::new("年月", t("202611"))
            .output_schema(&schema)
            .is_err()
    );
}

#[test]
fn switch_routes() {
    let schema = Schema::new(vec![
        Field::new("n", DataType::Integer),
        Field::new("s", DataType::String),
    ]);
    let row = |n: Value, s: &str| Row {
        row: 1,
        values: vec![n, t(s)],
    };
    let mut sw = Switch::new(
        "n".into(),
        vec![("1".into(), "one".into()), ("".into(), "none".into())],
        false,
        false,
    );
    sw.output_schema(&schema).unwrap();
    assert_eq!(sw.route(&row(Value::Int(1), "")), Some("one"));
    assert_eq!(sw.route(&row(Value::Null, "")), Some("none"));
    assert!(matches!(
        sw.apply(row(Value::Int(2), "")).unwrap(),
        Outcome::Skip
    ));
    let mut sw = Switch::new(
        "s".into(),
        vec![("返".into(), "back".into()), ("品".into(), "goods".into())],
        true,
        true,
    );
    sw.output_schema(&schema).unwrap();
    assert_eq!(sw.route(&row(Value::Null, "返品")), Some("back"));
    assert_eq!(sw.route(&row(Value::Null, "商品")), Some("goods"));
    assert_eq!(sw.route(&row(Value::Null, "通常")), None);
    assert!(matches!(
        sw.apply(row(Value::Null, "通常")).unwrap(),
        Outcome::Keep(_)
    ));
    let mut bad = Switch::new("n".into(), vec![("x".into(), "a".into())], false, false);
    assert!(
        bad.output_schema(&schema)
            .unwrap_err()
            .message
            .contains("case value")
    );
}

#[test]
fn sequences() {
    let schema = Schema::new(vec![Field::new("g", DataType::String)]);
    let run = |mut s: Sequence, gs: &[&str]| -> Vec<i64> {
        s.output_schema(&schema).unwrap();
        gs.iter()
            .map(|g| {
                match s
                    .apply(Row {
                        row: 1,
                        values: vec![t(g)],
                    })
                    .unwrap()
                {
                    Outcome::Keep(r) => match r.values[1] {
                        Value::Int(i) => i,
                        _ => panic!(),
                    },
                    _ => panic!(),
                }
            })
            .collect()
    };
    let g = ["a", "a", "b", "b", "a"];
    assert_eq!(
        run(Sequence::new("n".into(), 1, 1, None, vec![]), &g),
        [1, 2, 3, 4, 5]
    );
    assert_eq!(
        run(Sequence::new("n".into(), 10, 5, Some(20), vec![]), &g),
        [10, 15, 20, 10, 15]
    );
    assert_eq!(
        run(Sequence::new("n".into(), 1, 1, None, vec!["g".into()]), &g),
        [1, 2, 1, 2, 1]
    );
    let mut dup = Sequence::new("g".into(), 1, 1, None, vec![]);
    assert!(dup.output_schema(&schema).is_err());
}

#[test]
fn split_kept_columns_can_append_without_changing_default_order() {
    let input = Schema::new(vec![
        Field::new("source", DataType::String),
        Field::new("tail", DataType::String),
    ]);
    for (append, expected_names, expected_values) in [
        (
            false,
            vec!["source", "first", "second", "tail"],
            vec!["a,b", "a", "b", "z"],
        ),
        (
            true,
            vec!["source", "tail", "first", "second"],
            vec!["a,b", "z", "a", "b"],
        ),
    ] {
        let mut split = Split::new(
            "source".into(),
            Separator::Text(",".into()),
            vec!["first".into(), "second".into()],
            true,
        )
        .append_kept(append);
        assert_eq!(
            split
                .output_schema(&input)
                .unwrap()
                .names()
                .collect::<Vec<_>>(),
            expected_names
        );
        let Outcome::Keep(row) = split
            .apply(Row {
                row: 1,
                values: vec![t("a,b"), t("z")],
            })
            .unwrap()
        else {
            panic!()
        };
        assert_eq!(
            row.values,
            expected_values.into_iter().map(t).collect::<Vec<_>>()
        );
    }
}

#[test]
fn splits() {
    let schema = Schema::new(vec![
        Field::new("a", DataType::String),
        Field::new("b", DataType::String),
    ]);
    let row = |a: &str| Row {
        row: 1,
        values: vec![t(a), t("x")],
    };
    let mut sp = Split::new(
        "a".into(),
        Separator::Text(" ".into()),
        vec!["p".into(), "q".into()],
        false,
    );
    let out = sp.output_schema(&schema).unwrap();
    assert_eq!(
        out.fields
            .iter()
            .map(|f| f.name.as_str())
            .collect::<Vec<_>>(),
        ["p", "q", "b"]
    );
    match sp.apply(row("東京都 千代田区 丸の内")).unwrap() {
        Outcome::Keep(r) => assert_eq!(r.values, [t("東京都"), t("千代田区"), t("x")]),
        _ => panic!(),
    }
    match sp.apply(row("大阪府")).unwrap() {
        Outcome::Keep(r) => assert_eq!(r.values, [t("大阪府"), Value::Null, t("x")]),
        _ => panic!(),
    }
    let mut sr = SplitRows::new(
        "a".into(),
        Separator::Pattern(regex::Regex::new("[;、]").unwrap()),
        Some("part".into()),
        Some("no".into()),
    );
    sr.output_schema(&schema).unwrap();
    match sr.apply(row("A;B、C")).unwrap() {
        Outcome::Many(rows) => {
            assert_eq!(rows.len(), 3);
            assert_eq!(rows[2].values, [t("A;B、C"), t("x"), t("C"), Value::Int(3)]);
        }
        _ => panic!(),
    }
    let mut sr = SplitRows::new("a".into(), Separator::Text(",".into()), None, None);
    sr.output_schema(&schema).unwrap();
    match sr
        .apply(Row {
            row: 1,
            values: vec![Value::Null, t("x")],
        })
        .unwrap()
    {
        Outcome::Many(rows) => assert_eq!(rows.len(), 1),
        _ => panic!(),
    }
}
