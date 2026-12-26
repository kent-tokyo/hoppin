use super::*;
#[test]
fn dynamic_delay_uses_row_fields_and_validates_values() {
    let mut delay = DynamicDelay::new(1, 1000, Some("amount".into()), Some("scale".into()));
    let schema = Schema::new(vec![
        Field::new("amount", DataType::String),
        Field::new("scale", DataType::String),
    ]);
    assert_eq!(delay.output_schema(&schema).unwrap(), schema);
    let row = |amount, scale| Row {
        row: 1,
        values: vec![amount, scale],
    };
    for (amount, scale) in [
        (Value::Null, Value::Null),
        (Value::Text("0".into()), Value::Text("ms".into())),
        (Value::Text("0.4".into()), Value::Text("secs".into())),
        (Value::Text("NaN".into()), Value::Text("ms".into())),
    ] {
        assert!(matches!(
            delay.apply(row(amount, scale)).unwrap(),
            Outcome::Keep(_)
        ));
    }
    assert!(
        delay
            .apply(row(Value::Text("-2".into()), Value::Text("ms".into())))
            .is_err()
    );
    assert!(
        delay
            .apply(row(Value::Text("bad".into()), Value::Text("ms".into())))
            .is_err()
    );
    assert!(
        delay
            .apply(row(Value::Text("0".into()), Value::Text("bad".into())))
            .is_err()
    );
    assert!(
        delay
            .apply(row(
                Value::Text("999999999999999999999".into()),
                Value::Text("h".into())
            ))
            .is_err()
    );
    let mut missing = DynamicDelay::new(0, 1, Some("missing".into()), None);
    assert!(missing.output_schema(&schema).is_err());
}

#[test]
fn delay_waits_for_each_row_and_preserves_it() {
    let mut delay = Delay::new(15);
    let schema = Schema::new(vec![]);
    assert_eq!(delay.output_schema(&schema).unwrap(), schema);
    let row = Row {
        row: 4,
        values: vec![],
    };
    let started = std::time::Instant::now();
    for _ in 0..2 {
        match delay.apply(row.clone()).unwrap() {
            Outcome::Keep(actual) => assert_eq!(actual, row),
            _ => panic!("delay did not forward the row"),
        }
    }
    assert!(started.elapsed() >= std::time::Duration::from_millis(30));
}
