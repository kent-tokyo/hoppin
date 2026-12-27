use super::*;
#[test]
fn hop_enclosures_preserve_quotes_and_handle_unfinished_parts() {
    assert_eq!(
        split(r#"ACME,"Tokyo, Japan",JPY"#, ",", "\""),
        ["ACME", "\"Tokyo, Japan\"", "JPY"]
    );
    assert_eq!(split(r#"a,"unclosed,x"#, ",", "\""), ["a"]);
    assert_eq!(split("a,,", ",", "\""), ["a"]);
    assert_eq!(split("", ",", "\""), [""]);
    assert_eq!(split("a|<<x|y>>|b", "|", "<<"), ["a"]); // unmatched multi-character enclosure
    assert_eq!(split("a|##x|y##|b", "|", "##"), ["a", "##x|y##", "b"]);
}
#[test]
fn combined_enclosure_and_escape_follow_hop_chunk_order() {
    assert_eq!(
        split_combined(r#"ACME,"Tokyo, Japan",JPY"#, ",", "\"", "\\").unwrap(),
        ["ACME", "\"Tokyo, Japan\"", "JPY"]
    );
    assert_eq!(
        split_combined(r#"A\,B,"C,D",E"#, ",", "\"", "\\").unwrap(),
        ["A\\", "B", "\"C,D\"", "E"]
    );
    assert_eq!(
        split_combined(r#""AB"\,"CD",X"#, ",", "\"", "\\").unwrap(),
        ["\"AB\",\"CD\"", "X"]
    );
    assert_eq!(
        split_combined(r#""x"\,plain,"y""#, ",", "\"", "\\").unwrap(),
        ["\"x\",", "plain\"y\""]
    );
    assert!(split_combined(r#""A\,B",C"#, ",", "\"", "\\").is_err());
    assert_eq!(
        split_combined(r#"a,"unfinished,x"#, ",", "\"", "\\").unwrap(),
        ["a"]
    );
}

#[test]
fn escaped_delimiters_follow_hop_rules() {
    assert_eq!(
        split_escaped(r"corp\, ltd,USD", ",", r"\"),
        ["corp, ltd", "USD"]
    );
    assert_eq!(split_escaped(r"a\,b\,c,d", ",", r"\"), ["a,b,c", "d"]);
    assert_eq!(split_escaped(r"a,\,b", ",", r"\"), ["a", ",b"]);
    assert_eq!(split_escaped(r"a\,", ",", r"\"), ["a,"]);
    assert_eq!(split_escaped("a,,", ",", r"\"), ["a"]);
    assert_eq!(split_escaped("", ",", r"\"), [""]);
    assert_eq!(split_escaped(r"a##||b||c", "||", "##"), ["a||b", "c"]);
}

#[test]
fn schema_order_empty_values_and_collisions() {
    let schema = Schema::new(vec![
        Field::new("source", DataType::String),
        Field::new("tail", DataType::Integer),
    ]);
    for keep in [false, true] {
        let mut step = HopFieldSplit::new(
            "source".into(),
            ",".into(),
            "\"".into(),
            vec!["x".into(), "y".into(), "z".into()],
            keep,
        );
        let out = step.output_schema(&schema).unwrap();
        let expected: Vec<&str> = if keep {
            vec!["source", "tail", "x", "y", "z"]
        } else {
            vec!["x", "y", "z", "tail"]
        };
        assert_eq!(out.names().collect::<Vec<_>>(), expected);
        let Outcome::Keep(row) = step
            .apply(Row {
                row: 1,
                values: vec![Value::Text("a,,".into()), Value::Int(7)],
            })
            .unwrap()
        else {
            panic!()
        };
        let start = if keep { 2 } else { 0 };
        assert_eq!(
            &row.values[start..start + 3],
            &[Value::Text("a".into()), Value::Null, Value::Null]
        );
    }
    assert!(
        HopFieldSplit::new(
            "source".into(),
            ",".into(),
            "\"".into(),
            vec!["tail".into()],
            false
        )
        .output_schema(&schema)
        .is_err()
    );
}
