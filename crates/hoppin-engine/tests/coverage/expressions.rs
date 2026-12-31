//! Expressions evaluated against typed rows: results, NULLs and messages.

use hoppin_core::data::{DataType, Field, Schema, Value};
use hoppin_engine::expr::{conform, conform_into, parse};

fn schema() -> Schema {
    let dec = DataType::Decimal {
        precision: 18,
        scale: 2,
    };
    Schema::new(vec![
        Field::new("i", DataType::Integer),
        Field::new("s", DataType::String),
        Field::new("d", dec),
        Field::new("f", DataType::Float),
        Field::new("n", DataType::String),
        Field::new("b", DataType::Boolean),
    ])
}

fn row() -> Vec<Value> {
    vec![
        Value::Int(5),
        Value::Text("abc".into()),
        Value::Decimal("2.50".into()),
        Value::Float(1.5),
        Value::Null,
        Value::Bool(true),
    ]
}

fn run(src: &str) -> Result<String, String> {
    let mut e = parse(src)?;
    e.resolve(&schema())?;
    let _ = e.data_type();
    let _ = e.describe();
    Ok(e.value(&row())?.to_string())
}

#[test]
fn values() {
    for (src, want) in [
        ("-i", "-5"),
        ("-d", "-2.50"),
        ("-f", "-1.5"),
        ("-n", ""),
        ("i + 1", "6"),
        ("concat(s, i)", "abc5"),
        ("case when i > 1 then 'x' else 'y' end", "x"),
        ("case when i > 9 then 'x' end", ""),
        ("case when i > 9 then 'x' when b then 'z' end", "z"),
    ] {
        let got = run(src).unwrap_or_else(|e| panic!("{src}: {e}"));
        assert_eq!(got, want, "{src}");
    }
}

#[test]
fn conditions() {
    for (src, want) in [
        ("i = 5 and s = 'abc'", "true"),
        ("i = 5 and s = 'x'", "false"),
        ("i = 1 or b", "true"),
        ("i = 1 or s = 'x'", "false"),
        ("not i = 1", "true"),
        ("i != 5", "false"),
        ("i < 6 and i <= 5 and i >= 5 and i > 4", "true"),
        ("n is null", "true"),
        ("s is not null", "true"),
        ("n = 1", "false"),
        ("i in (1, 5)", "true"),
        ("i not in (1, 2)", "true"),
        ("n in (1)", "false"),
        ("s contains 'b'", "true"),
        ("s starts with 'a'", "true"),
        ("s ends with 'c'", "true"),
        ("s not contains 'b'", "false"),
        ("n contains 'b'", "false"),
        ("i", "true"),
        ("n", "false"),
        ("f", "true"),
        ("d", "true"),
    ] {
        let mut e = parse(src).unwrap_or_else(|e| panic!("{src}: {e}"));
        e.resolve(&schema()).unwrap();
        let got = e.eval(&row()).unwrap_or_else(|e| panic!("{src}: {e}"));
        assert_eq!(got.to_string(), want, "{src}");
    }
}

#[test]
fn syntax_messages() {
    for (src, want) in [
        ("", "empty"),
        ("i @ 1", "unexpected"),
        ("i is 1", "expected `null`"),
        ("i in (1 2)", "expected `,` or `)`"),
        ("s starts 'a'", "expected `with`"),
        ("s not 'a'", "after `not`"),
        ("upper(s s)", "expected `,` or `)`"),
        ("i + )", "expected a column or value"),
        ("case when i 1 end", "expected `then`"),
        ("case when i then 1", "expected `when`"),
        ("i i", "unexpected"),
    ] {
        match parse(src) {
            Ok(_) => panic!("{src}: accepted"),
            Err(e) => assert!(e.contains(want), "{src}: {e}"),
        }
    }
}

#[test]
fn row_errors() {
    let fails = |src: &str, want: &str| {
        let mut e = parse(src).unwrap();
        e.resolve(&schema()).unwrap();
        let got = e.value(&row()).map(|v| v.to_string());
        match got {
            Ok(v) => panic!("{src}: {v}"),
            Err(m) => assert!(m.contains(want), "{src}: {m}"),
        }
    };
    fails("s + 1", "not a number");
    fails("i > s", "not a number");
    fails("s > i", "not a number");
    fails("s and b", "not true or false");
    fails("i / 0", "");
    fails(
        "i + '999999999999999999999999999999999999999'",
        "too many digits",
    );
    fails("i * '99999999999999999999999999999999999999'", "38 at most");
}

#[test]
fn unknown_columns() {
    let mut e = parse("zz = 1").unwrap();
    assert!(e.resolve(&schema()).unwrap_err().contains("zz"));
    let mut e = parse("i*s = 1").unwrap();
    let _ = e.resolve(&schema());
}

#[test]
fn conversions() {
    let dec = DataType::Decimal {
        precision: 18,
        scale: 2,
    };
    let t = |s: &str| Value::Text(s.into());
    let cases = [
        (Value::Null, DataType::Integer, Some("")),
        (Value::Int(1), DataType::Integer, Some("1")),
        (Value::Int(1), DataType::String, Some("1")),
        (Value::Decimal("2.0".into()), DataType::Integer, Some("2")),
        (Value::Decimal("2.5".into()), DataType::Integer, None),
        (t(" 1,200 "), DataType::Integer, Some("1200")),
        (Value::Bool(true), DataType::Integer, None),
        (Value::Int(3), dec, Some("3")),
        (Value::Float(1.5), dec, Some("1.5")),
        (t("1.5"), dec, Some("1.5")),
        (Value::Bool(true), dec, None),
        (Value::Int(3), DataType::Float, Some("3")),
        (Value::Decimal("1.5".into()), DataType::Float, Some("1.5")),
        (t("1.5"), DataType::Float, Some("1.5")),
        (Value::Bool(true), DataType::Float, None),
        (t("2026/01/02"), DataType::Date, Some("2026-01-02")),
        (Value::Int(1), DataType::Date, None),
        (Value::Int(1), DataType::Timestamp, None),
        (t("yes"), DataType::Boolean, Some("true")),
        (t("0"), DataType::Boolean, Some("false")),
        (t("maybe"), DataType::Boolean, None),
        (Value::Int(1), DataType::Boolean, None),
    ];
    for (v, ty, want) in cases {
        let got = conform(&v, ty).map(|v| v.to_string());
        assert_eq!(got.as_deref(), want, "{v:?} -> {ty:?}");
        let _ = conform_into(v, ty);
    }
    assert!(conform(&t("2026-01-02 03:04:05"), DataType::Timestamp).is_some());
    assert!(conform(&t("2026-01-02"), DataType::Timestamp).is_some());
    let date = conform(&t("2026-01-02"), DataType::Date).unwrap();
    assert!(conform(&date, DataType::Timestamp).is_some());
}

#[test]
fn hop_javascript_operators() {
    for (src, want) in [
        ("hop_js('add', i, 2)", "7"),
        ("hop_js('add', s, i)", "abc5"),
        ("hop_js('sub', i, 2)", "3"),
        ("hop_js('mul', f, 2)", "3"),
        ("hop_js('mod', i, 3)", "2"),
        ("hop_js('neg', i)", "-5"),
        ("hop_js('neg', f)", "-1.5"),
        ("hop_js('eq', i, '5', 0)", "true"),
        ("hop_js('seq', i, '5', 0)", "false"),
        ("hop_js('ne', i, 4, 0)", "true"),
        ("hop_js('le', i, 5)", "true"),
        ("hop_js('lt', s, 'b')", "true"),
        ("hop_js('truthy', n)", "false"),
        ("hop_js('truthy', f)", "true"),
        ("hop_js('truthy', i)", "true"),
        ("hop_js('or', n, s, 0)", "abc"),
        ("hop_js('and', s, i, 0)", "5"),
        ("hop_js('str', b)", "true"),
        ("hop_js('str', 'x')", "x"),
        ("hop_js('to_string', n)", ""),
        ("hop_js('to_integer', ' 12 ')", "12"),
        ("hop_js('to_integer', f)", "1"),
        ("hop_js('to_number', n)", ""),
        ("hop_js('to_number', d)", "2.50"),
        ("hop_js('number', n)", "0"),
        ("hop_js('number', b)", "1"),
        ("hop_js('parse_int', '42px')", "42"),
        ("hop_js('parse_float', '1.5e2x')", "150"),
        ("hop_js('str2num', '1,234')", "1234"),
        ("hop_js('num2str', 1234567.5)", "1,234,567.5"),
        ("hop_js('num2str', -1000)", "-1,000"),
        ("hop_js('num2str', n)", ""),
        ("hop_js('round', d)", "3"),
        ("hop_js('floor', d)", "2"),
        ("hop_js('ceil', d)", "3"),
        ("hop_js('abs', i)", "5"),
        ("hop_js('round', f)", "2"),
        ("hop_js('ceil', f)", "2"),
        ("hop_js('floor', f)", "1"),
    ] {
        let got = run(src).unwrap_or_else(|e| panic!("{src}: {e}"));
        assert_eq!(got, want, "{src}");
    }
    for (src, why) in [
        ("hop_js('str2num', 'abc')", "is not a number"),
        ("hop_js('to_integer', 'abc')", "not a whole number"),
        ("hop_js('to_number', 'abc')", "not a number"),
        ("hop_js('num2str', 'abc')", "not a number"),
        ("hop_js('str', to_date('2026-01-02'))", "depends on Java"),
        ("hop_js('nope', 1)", "unknown operator"),
        ("hop_js('add', 1)", "needs another value"),
    ] {
        let e = run(src).expect_err(src);
        assert!(e.contains(why), "{src}: {e}");
    }
}
