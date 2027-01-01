use super::*;

fn run(code: &str, fields: &[(&str, &str)], values: &[Value]) -> Result<Value, String> {
    let fields: Vec<_> = fields
        .iter()
        .map(|(n, t)| (n.to_string(), t.to_string()))
        .collect();
    Program::new(code, &fields)?.run(&fields, values)
}

fn text(s: &str) -> Value {
    Value::Text(s.into())
}

#[test]
fn arithmetic_follows_java_types() {
    let n = [("n", "Integer")];
    assert_eq!(run("n / 2", &n, &[Value::Int(7)]), Ok(Value::Int(3)));
    assert_eq!(run("n / 2.0", &n, &[Value::Int(7)]), Ok(Value::Float(3.5)));
    assert_eq!(
        run("Math.round(n * 100.0 / 3) / 100.0", &n, &[Value::Int(2)]),
        Ok(Value::Float(0.67))
    );
    assert!(run("n / 0", &n, &[Value::Int(7)]).is_err());
    assert!(run("n + 1", &n, &[Value::Null]).is_err());
}

#[test]
fn texts_join_and_nulls_stop_where_java_would() {
    let s = [("s", "String")];
    assert_eq!(
        run("\"CSV-\" + s", &s, &[Value::Null]),
        Ok(text("CSV-null"))
    );
    assert_eq!(run("\"x\" + 10000000.0", &[], &[]), Ok(text("x1.0E7")));
    assert_eq!(
        run(
            "s == null ? null : (s.endsWith(\".0\") ? s.substring(0, s.length() - 2) : s)",
            &s,
            &[text("75001.0")]
        ),
        Ok(text("75001"))
    );
    assert!(run("s.trim()", &s, &[Value::Null]).is_err());
    assert_eq!(
        run(
            "s != null && s.matches(\"\\\\d{5}\") ? 1 : 0",
            &s,
            &[text("75001")]
        ),
        Ok(Value::Int(1))
    );
    assert_eq!(
        run(
            "org.apache.commons.lang3.StringUtils.stripAccents(s)",
            &s,
            &[text("São Łódź")]
        ),
        Ok(text("Sao Lodz"))
    );
    assert_eq!(
        run(
            "org.apache.commons.text.WordUtils.capitalizeFully(s)",
            &s,
            &[text("dr. JOHN smith")]
        ),
        Ok(text("Dr. John Smith"))
    );
}

#[test]
fn what_java_compares_by_reference_is_refused() {
    let f = [("a", "String"), ("b", "Integer"), ("c", "Integer")];
    let fields: Vec<_> = f
        .iter()
        .map(|(n, t)| (n.to_string(), t.to_string()))
        .collect();
    for code in ["a == \"x\"", "b == c", "System.getenv(a)", "a.split(\",\")"] {
        assert!(check_java_expression(code, &fields).is_err(), "{code}");
    }
    assert_eq!(
        check_java_expression("b == 1 ? a : null", &fields),
        Ok((vec!["b".to_string(), "a".to_string()], "String"))
    );
}

#[test]
fn text_methods_and_literals() {
    let s = [("s", "String")];
    let value = [text(" Ab,c ")];
    for (code, want) in [
        ("s.trim().equals(\"Ab,c\")", Value::Bool(true)),
        ("s.trim().isEmpty()", Value::Bool(false)),
        ("s.trim().startsWith(\"A\")", Value::Bool(true)),
        ("s.contains(\",\") && !false", Value::Bool(true)),
        ("s.trim().toUpperCase()", text("AB,C")),
        ("s.trim().toLowerCase()", text("ab,c")),
        ("\"a\\n\\t\\r\"", text("a\n\t\r")),
        ("true ? 1L : 2", Value::Int(1)),
        ("false ? null : 3", Value::Int(3)),
        ("true ? 1 : 2.5", Value::Float(1.0)),
    ] {
        assert_eq!(run(code, &s, &value), Ok(want), "{code}");
    }
}

#[test]
fn what_is_not_the_supported_java_says_why() {
    let fields = [("s".to_string(), "String".to_string())];
    let deep = "(".repeat(200) + "1" + &")".repeat(200);
    for (code, why) in [
        ("99999999999999999999", "is not supported"),
        ("1.2.3", "is not supported"),
        ("\"open", "closing quote"),
        ("\"\\q\"", "escape"),
        ("#", "is not supported"),
        ("(1", "is expected"),
        (deep.as_str(), "too deeply"),
        ("s ? 1 : 2", "not a boolean"),
        ("true ? s : 1", "different types"),
        ("!s", "needs a boolean"),
        ("-s", "needs a number"),
        ("s.", "method name"),
        ("s - 1", "not supported between"),
        ("*", "not expected"),
        ("Math.abs(1, 2)", "one argument"),
        ("Math.round(s)", "not supported for this type"),
        ("1.trim()", ""),
        ("s.matches(s)", "literal pattern"),
    ] {
        let e = check_java_expression(code, &fields).expect_err(code);
        assert!(e.contains(why), "{code}: {e}");
    }
}
