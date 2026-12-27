use super::*;

fn config(single: bool) -> JsonGroupConfig {
    JsonGroupConfig {
        output: "result".into(),
        keys: vec!["group".into()],
        fields: vec![JsonField {
            column: "value".into(),
            element: "value".into(),
            fragment: false,
            without_enclosing: false,
            remove_if_blank: false,
        }],
        block: "result".into(),
        array_single: false,
        single_item: single,
        size: None,
    }
}
fn row(n: u64, group: &str, value: Value) -> Row {
    Row {
        row: n,
        values: vec![Value::Text(group.into()), value],
    }
}
#[test]
fn emits_consecutive_groups_and_keeps_exact_decimals() {
    let mut t = JsonGroup::new(config(false));
    t.output_schema(&Schema::new(vec![
        Field::new("group", DataType::String),
        Field::new(
            "value",
            DataType::Decimal {
                precision: 20,
                scale: 2,
            },
        ),
    ]))
    .unwrap();
    assert_eq!(
        t.apply(row(1, "a", Value::Decimal("123456789012345678.90".into())))
            .unwrap(),
        Outcome::Hold
    );
    assert_eq!(t.apply(row(2, "a", Value::Int(2))).unwrap(), Outcome::Hold);
    let Outcome::Keep(first) = t.apply(row(3, "b", Value::Null)).unwrap() else {
        panic!("first group")
    };
    assert_eq!(first.values[0], Value::Text("a".into()));
    assert_eq!(
        first.values[1],
        Value::Text("{\"result\":[{\"value\":123456789012345678.90},{\"value\":2}]}".into())
    );
    let last = t.finish().unwrap().next().unwrap().unwrap();
    assert_eq!(
        last.values[1],
        Value::Text("{\"result\":{\"value\":null}}".into())
    );
    assert!(t.finish().unwrap().next().is_none());
}
#[test]
fn single_item_collects_non_null_values() {
    let mut t = JsonGroup::new(config(true));
    t.output_schema(&Schema::new(vec![
        Field::new("group", DataType::String),
        Field::new("value", DataType::String),
    ]))
    .unwrap();
    t.apply(row(1, "a", Value::Text("東京".into()))).unwrap();
    t.apply(row(2, "a", Value::Null)).unwrap();
    t.apply(row(3, "a", Value::Text("大阪".into()))).unwrap();
    let result = t.finish().unwrap().next().unwrap().unwrap();
    assert_eq!(
        result.values[1],
        Value::Text("{\"result\":{\"value\":[\"東京\",\"大阪\"]}}".into())
    );
}
#[test]
fn empty_input_and_utf16_size() {
    let mut c = config(false);
    c.size = Some("size".into());
    let mut t = JsonGroup::new(c);
    let output = t
        .output_schema(&Schema::new(vec![
            Field::new("group", DataType::String),
            Field::new("value", DataType::String),
        ]))
        .unwrap();
    assert_eq!(output.fields[2].ty, DataType::Integer);
    assert!(t.finish().unwrap().next().is_none());
    t.apply(row(1, "a", Value::Text("😀".into()))).unwrap();
    let result = t.finish().unwrap().next().unwrap().unwrap();
    let Value::Text(text) = &result.values[1] else {
        panic!("text")
    };
    assert_eq!(
        result.values[2],
        Value::Int(text.encode_utf16().count() as i64)
    );
}

#[test]
fn fragments_merge_and_invalid_fragments_fail() {
    let mut c = config(false);
    c.fields[0].fragment = true;
    c.fields[0].without_enclosing = true;
    c.block.clear();
    let mut t = JsonGroup::new(c);
    t.output_schema(&Schema::new(vec![
        Field::new("group", DataType::String),
        Field::new("value", DataType::String),
    ]))
    .unwrap();
    t.apply(row(1, "a", Value::Text("{\"x\":1}".into())))
        .unwrap();
    assert_eq!(
        t.finish().unwrap().next().unwrap().unwrap().values[1],
        Value::Text("{\"x\":1}".into())
    );
    assert!(t.apply(row(2, "b", Value::Text("[1]".into()))).is_err());
}
