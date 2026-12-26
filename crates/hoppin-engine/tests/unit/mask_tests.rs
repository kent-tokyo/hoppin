use super::*;
use hoppin_core::data::Field;

fn run(columns: Vec<MaskColumn>, schema: Schema, rows: Vec<Vec<Value>>) -> Vec<Vec<Value>> {
    let mut m = Mask::new(columns);
    m.output_schema(&schema).unwrap();
    rows.into_iter()
        .map(|values| match m.apply(Row { row: 1, values }).unwrap() {
            Outcome::Keep(r) => r.values,
            _ => panic!("kept"),
        })
        .collect()
}

fn text(s: &str) -> Value {
    Value::Text(s.into())
}

#[test]
fn running_numbers_with_and_without_memory() {
    let schema = Schema::new(vec![
        Field::new("name", DataType::String),
        Field::new("tel", DataType::String),
    ]);
    let mut name = MaskColumn::new("name");
    name.prefix = "fn".into();
    name.start = 1000;
    name.remember = true;
    name.trim = true;
    name.ignore_case = true;
    let mut tel = MaskColumn::new("tel");
    tel.prefix = "tel".into();
    let out = run(
        vec![name, tel],
        schema,
        vec![
            vec![text("Matt"), text("1")],
            vec![text(" MATT "), text("1")],
            vec![text("Ann"), text("")],
            vec![Value::Null, Value::Null],
        ],
    );
    assert_eq!(out[0], vec![text("fn1000"), text("tel1")]);
    assert_eq!(out[1], vec![text("fn1000"), text("tel2")]);
    assert_eq!(out[2], vec![text("fn1001"), text("")]);
    assert_eq!(out[3], vec![Value::Null, Value::Null]);
}

#[test]
fn columns_share_a_pattern() {
    let schema = Schema::new(vec![
        Field::new("a", DataType::Integer),
        Field::new(
            "b",
            DataType::Decimal {
                precision: 9,
                scale: 2,
            },
        ),
    ]);
    let col = |n: &str| {
        let mut c = MaskColumn::new(n);
        c.pattern = Some("nr".into());
        c.start = 500;
        c.remember = true;
        c.prefix = "x".into();
        c
    };
    let out = run(
        vec![col("a"), col("b")],
        schema,
        vec![
            vec![Value::Int(42), Value::Decimal("42.00".into())],
            vec![Value::Int(7), Value::Decimal("7.50".into())],
        ],
    );
    assert_eq!(out[0], vec![Value::Int(500), Value::Decimal("500".into())]);
    assert_eq!(out[1], vec![Value::Int(501), Value::Decimal("502".into())]);
}

#[test]
fn uuid_and_fixed_values() {
    let schema = Schema::new(vec![
        Field::new("a", DataType::String),
        Field::new("b", DataType::String),
        Field::new("c", DataType::Integer),
    ]);
    let mut a = MaskColumn::new("a");
    a.uuid = true;
    let mut b = MaskColumn::new("b");
    b.value = MaskValue::Empty;
    let mut c = MaskColumn::new("c");
    c.value = MaskValue::Null;
    let out = run(
        vec![a, b, c],
        schema,
        vec![vec![text("x"), text("y"), Value::Int(3)]],
    );
    let Value::Text(u) = &out[0][0] else { panic!() };
    assert_eq!(u.len(), 36);
    assert_eq!(&u[14..15], "4");
    assert_eq!(out[0][1..], [text(""), Value::Null]);
}

#[test]
fn wrong_column_types_are_refused() {
    let schema = Schema::new(vec![Field::new("d", DataType::Date)]);
    let mut m = Mask::new(vec![MaskColumn::new("d")]);
    let e = m.output_schema(&schema).unwrap_err().to_string();
    assert!(e.contains("column `d` is date"), "{e}");
}

#[test]
fn toml_round_trip() {
    let v: toml::Table = toml::from_str(
            r#"columns = [{ column = "n", prefix = "fn", start = 7, remember = true, ignore-case = true }, "m"]"#,
        )
        .unwrap();
    let cols = parse(&v["columns"], "step").unwrap();
    let text = to_toml(&cols, |s| format!("{s:?}"));
    let back: toml::Table = toml::from_str(&text).unwrap();
    assert_eq!(parse(&back["columns"], "step").unwrap(), cols);
    assert!(parse(&toml::Value::Array(vec![]), "step").is_err());
}
