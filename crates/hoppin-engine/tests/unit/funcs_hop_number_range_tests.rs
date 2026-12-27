use super::*;
fn s(v: &str) -> Expr {
    Expr::Lit(Value::Text(v.into()))
}
fn rules() -> Vec<Rule> {
    compile(&[
        Expr::Lit(Value::Null),
        s("fallback"),
        s(""),
        s("10"),
        s("small"),
        s("5"),
        s("20"),
        s("overlap"),
        s("20"),
        s(""),
        s("large"),
    ])
    .unwrap()
}
#[test]
fn bounds_overlaps_null_and_default() {
    let rules = rules();
    let fallback = Value::Text("outside".into());
    for (value, expected) in [
        (Value::Int(4), "small"),
        (Value::Int(5), "small,overlap"),
        (Value::Int(10), "overlap"),
        (Value::Int(20), "large"),
        (Value::Null, "outside"),
        (Value::Float(f64::MAX), "outside"),
        (Value::Float(f64::NAN), "outside"),
    ] {
        assert_eq!(
            evaluate(&value, fallback.clone(), &rules).unwrap(),
            Value::Text(expected.into())
        );
    }
    assert!(evaluate(&Value::Text("invalid".into()), fallback, &rules).is_err());
}
#[test]
fn uses_hop_double_precision_and_checks_rules() {
    let r = compile(&[
        s("input"),
        s("default"),
        s("9007199254740992"),
        s("9007199254740994"),
        s("match"),
    ])
    .unwrap();
    assert_eq!(
        evaluate(&Value::Int(9007199254740993), Value::Null, &r).unwrap(),
        Value::Text("match".into())
    );
    assert!(compile(&[s("input"), s("default"), s("broken")]).is_err());
    assert!(compile(&[s("input"), s("default"), s("bad"), s("5"), s("value")]).is_err());
}
