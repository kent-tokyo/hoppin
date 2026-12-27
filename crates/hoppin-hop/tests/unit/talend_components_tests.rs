use super::printed_text;

#[test]
fn only_fixed_text_is_read_from_java_code() {
    let code = "// note\nSystem.out.println(\"a\");\n\nSystem.out.println(\"b\");";
    assert_eq!(printed_text(code).as_deref(), Some("a\nb"));
    for code in [
        "",
        "System.out.println(\"a\" + jobName);",
        "System.out.println(\"a\" + \"b\");",
        "System.exit(1);",
    ] {
        assert_eq!(printed_text(code), None, "{code}");
    }
}
