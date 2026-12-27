use super::*;

fn condition(rule: &str) -> Result<String, String> {
    let schema = Some(vec![("n".to_string(), Type::Integer)]);
    let all = tokens(rule)?;
    Condition {
        rule,
        tokens: &all,
        at: 0,
        schema: &schema,
    }
    .any()
}

#[test]
fn a_comparison_with_a_missing_value_is_false() {
    assert_eq!(
        condition("NOT $n$ > 2 AND MISSING $n$").unwrap(),
        "(not coalesce(`n` > 2, false)) and (`n` is null)"
    );
}

#[test]
fn refuses_what_is_not_converted() {
    assert!(condition("$n$ LIKE \"a*\"").is_err());
    assert!(condition("$n$ != 1").is_err());
    assert!(condition("$n$ = \"a\"").is_err());
}
