use super::*;

#[test]
fn grid_repeats_and_nulls() {
    let mut g = GridSource::new(
        "g",
        &["a".into(), "b".into()],
        vec![vec!["1".into(), "".into()], vec!["2".into(), "東京".into()]],
        2,
    );
    let mut got = Vec::new();
    while let Some(Item::Row(r)) = g.next_item().unwrap() {
        got.push(r.values);
    }
    assert_eq!(got.len(), 4);
    assert_eq!(got[0][1], Value::Null);
    assert_eq!(got[3][1], Value::Text("東京".into()));
    let mut none = GridSource::new("g", &["a".into()], vec![vec!["1".into()]], 0);
    assert!(none.next_item().unwrap().is_none());
}

#[test]
fn abort_and_detect_empty() {
    let schema = Schema::new(vec![Field::new("id", DataType::String)]);
    let row = |n: u64| Row {
        row: n,
        values: vec![Value::Text(n.to_string())],
    };
    let mut a = Abort::new("止める", 1, None);
    a.output_schema(&schema).unwrap();
    assert!(matches!(a.apply(row(1)).unwrap(), Outcome::Keep(_)));
    let e = a.apply(row(2)).unwrap_err().to_string();
    assert!(
        e.contains("step `止める` stopped the run: more than 1 rows reached it")
            && e.contains("id=2"),
        "{e}"
    );

    let mut d = DetectEmpty::default();
    d.output_schema(&schema).unwrap();
    assert_eq!(d.finish().unwrap().count(), 1);
    let mut d = DetectEmpty::default();
    d.output_schema(&schema).unwrap();
    assert!(matches!(d.apply(row(1)).unwrap(), Outcome::Skip));
    assert_eq!(d.finish().unwrap().count(), 0);
}
