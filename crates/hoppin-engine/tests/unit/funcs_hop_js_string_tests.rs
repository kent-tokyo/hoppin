use super::*;
fn t(s: &str) -> Value {
    Value::Text(s.into())
}
fn call(f: &str, a: &[Value]) -> Value {
    eval(f, a).unwrap()
}
#[test]
fn string_methods_use_javascript_utf16_offsets() {
    assert_eq!(call("hop_js_length", &[t("A😀B")]), Value::Int(4));
    assert_eq!(
        call("hop_js_index_of", &[t("A😀B😀"), t("😀"), Value::Int(2)]),
        Value::Int(4)
    );
    assert_eq!(
        call(
            "hop_js_last_index_of",
            &[t("A😀B😀"), t("😀"), Value::Int(3)]
        ),
        Value::Int(1)
    );
    assert_eq!(
        call("hop_js_includes", &[t("abc"), t("b"), Value::Int(2)]),
        Value::Bool(false)
    );
    assert_eq!(
        call("hop_js_starts_with", &[t("abc"), t("b"), Value::Int(1)]),
        Value::Bool(true)
    );
    assert_eq!(
        call("hop_js_ends_with", &[t("abc"), t("b"), Value::Int(2)]),
        Value::Bool(true)
    );
    assert_eq!(
        call(
            "hop_js_substring",
            &[t("abc"), Value::Int(3), Value::Int(1)]
        ),
        t("bc")
    );
    assert_eq!(
        call("hop_js_slice", &[t("abcd"), Value::Int(-3), Value::Int(-1)]),
        t("bc")
    );
    assert_eq!(call("hop_js_char_at", &[t("abc"), Value::Int(9)]), t(""));
    assert!(eval("hop_js_char_at", &[t("😀"), Value::Int(0)]).is_err());
    assert!(eval("hop_js_length", &[Value::Null]).is_err());
}
#[test]
fn replace_is_first_only_and_expands_javascript_tokens() {
    assert_eq!(
        call("hop_js_replace", &[t("aba"), t("a"), t("X")]),
        t("Xba")
    );
    assert_eq!(
        call("hop_js_replace", &[t("abc"), t("b"), t("$$:$&:$`:$'")]),
        t("a$:b:a:cc")
    );
    assert_eq!(
        call("hop_js_replace", &[t("abc"), t(""), t("X")]),
        t("Xabc")
    );
    assert_eq!(
        call("hop_js_replace", &[t("abc"), t("x"), t("X")]),
        t("abc")
    );
}
