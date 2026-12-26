#[test]
fn javascript_string_methods_translate_and_bad_literals_fail_closed() {
    for (source, expected) in [
        ("out = text.length;", "hop_js_length(text)"),
        (
            "out = text.substring(4, 1);",
            "hop_js_substring(text, 4, 1)",
        ),
        ("out = text.charAt(2);", "hop_js_char_at(text, 2)"),
        (
            "out = text.indexOf('x', 2);",
            "hop_js_index_of(text, 'x', 2)",
        ),
        ("out = text.includes('x');", "hop_js_includes(text, 'x')"),
        (
            "out = text.startsWith('x');",
            "hop_js_starts_with(text, 'x')",
        ),
        ("out = text.endsWith('x');", "hop_js_ends_with(text, 'x')"),
        (
            "out = text.replace('x', 'y');",
            "hop_js_replace(text, 'x', 'y')",
        ),
        (r#"out = "\uD83D\uDE00";"#, "'😀'"),
        (r#"out = "\x41\n";"#, "'A\n'"),
    ] {
        assert_eq!(one(source), expected, "{source}");
    }
    for source in [
        "out = 'unterminated",
        "/* unterminated",
        r#"out = "\uD83D";"#,
        r#"out = "\xQQ";"#,
        r#"out = "\123";"#,
    ] {
        assert!(translate(source).is_err(), "{source}");
    }
    let both = translate(r#"out = "say \"hello\" and 'bye'";"#).unwrap();
    assert!(both.0[0].expr.contains("''bye''"));
}

#[test]
fn row_status_supports_ordered_text_and_null_decisions() {
    let script = "var i = rowMeta.indexOfValue('1'); if (row[i] == null) pipeline_Status = ERROR_PIPELINE; else if (row[i] === '') pipeline_Status = SKIP_PIPELINE; else if ('footer' != row[i]) pipeline_Status = CONTINUE_PIPELINE; else pipeline_Status = SKIP_PIPELINE;";
    let parsed = row_status(script).unwrap().unwrap();
    assert_eq!(parsed.cases.len(), 3);
    assert_eq!(parsed.string_fields, ["1"]);
    assert_eq!(parsed.otherwise, "skip");
    assert!(parsed.cases[0].0.contains("`1` is null"));
    assert!(parsed.cases[1].0.contains("`1` = ''"));
    assert!(parsed.cases[2].0.starts_with("not "));
    let both_noncontinue = row_status("var i = rowMeta.indexOfValue('ym'); if (row[i] == null) pipeline_Status = SKIP_PIPELINE; else pipeline_Status = ERROR_PIPELINE;").unwrap().unwrap();
    assert_eq!(both_noncontinue.cases[0].1, "skip");
    assert_eq!(both_noncontinue.otherwise, "error");
    let no_op = row_status("var i = rowMeta.indexOfValue('ym'); if (row[i] == null) pipeline_Status = CONTINUE_PIPELINE;").unwrap().unwrap();
    assert_eq!(no_op.cases[0].1, "continue");
    assert_eq!(no_op.otherwise, "continue");
    let mut too_many =
        "var i = rowMeta.indexOfValue('ym'); if (row[i] == null) pipeline_Status = SKIP_PIPELINE;"
            .to_string();
    for _ in 0..64 {
        too_many.push_str(" else if (row[i] == null) pipeline_Status = SKIP_PIPELINE;");
    }
    assert!(row_status(&too_many).unwrap_err().contains("64"));
    for bad in [
        "var i = rowMeta.indexOfValue('ym'); if (row[i] == 0) pipeline_Status = SKIP_PIPELINE;",
        "var i = rowMeta.indexOfValue('ym'); if (row[i] == '${SECRET}') pipeline_Status = SKIP_PIPELINE;",
        "var i = rowMeta.indexOfValue('ym'); if (row[i] == 'x') pipeline_Status = SKIP_PIPELINE; else if (row[i] == 'y') pipeline_Status = ERROR_PIPELINE; notify();",
    ] {
        assert!(row_status(bad).is_err(), "{bad}");
    }
}

#[test]
fn row_status_rejects_unrecognized_or_effectful_scripts() {
    for script in [
        "var i = rowMeta.indexOfValue('ym'); if (row[i] == undefined) pipeline_Status = ERROR_PIPELINE;",
        "var i = rowMeta.indexOfValue('ym'); if (row[i] == null) { pipeline_Status = ERROR_PIPELINE; } ym = 'changed';",
        "var i = rowMeta.indexOfValue('ym'); if (row[j] == null) pipeline_Status = ERROR_PIPELINE;",
        "var ym = rowMeta.indexOfValue('ym'); if (ym == null) pipeline_Status = ERROR_PIPELINE;",
        "var pipeline_Status = rowMeta.indexOfValue('ym'); if (row[pipeline_Status] == null) pipeline_Status = ERROR_PIPELINE;",
        "var row = rowMeta.indexOfValue('ym'); if (row[row] == null) pipeline_Status = ERROR_PIPELINE;",
        "var i = rowMeta.indexOfValue('ym'); if (__hoppin_row_field_0 == null) pipeline_Status = ERROR_PIPELINE;",
        "var i = rowMeta.indexOfValue('ym'); var i = rowMeta.indexOfValue('other'); if (row[i] == null) pipeline_Status = ERROR_PIPELINE;",
        "var i = rowMeta.indexOfValue('ym'); if (row[i] == null) pipeline_Status = OTHER_STATUS;",
        "var i = rowMeta.indexOfValue('a`b'); if (row[i] == null) pipeline_Status = ERROR_PIPELINE;",
        r"var i = rowMeta.indexOfValue('\u0079m'); if (row[i] == null) pipeline_Status = ERROR_PIPELINE;",
        "var i = rowMeta.indexOfValue('ym'); if (row[i] == null) pipeline_Status = ERROR_PIPELINE; /*",
        "var i = rowMeta.indexOfValue('ym'); if (row[i] == null) { pipeline_Status = ERROR_PIPELINE; notify(); }",
    ] {
        assert!(row_status(script).is_err(), "{script}");
    }
    assert!(row_status("ym = 'ok';").unwrap().is_none());
}

#[test]
fn imports_requested_timestamp_and_numeric_idioms() {
    let script = r#"var tz = java.util.TimeZone.getTimeZone("Asia/Tokyo");
var fmt = new java.text.SimpleDateFormat("yyyy/MM/dd HH:mm:ss.SSS");
fmt.setTimeZone(tz);
ym = fmt.format(new java.util.Date());"#;
    let (assignments, _) = super::translate(script).unwrap();
    assert_eq!(assignments[0].name, "ym");
    assert_eq!(
        assignments[0].expr,
        "format_date(zoned_time('Asia/Tokyo'), 'yyyy/MM/dd HH:mm:ss.SSS')"
    );
    let (assignments, _) =
        super::translate(r#"ym = String(ym).replace(/,/g,"").replace(/\.0$/,"");"#).unwrap();
    assert!(assignments[0].expr.contains("regex_replace"));
    assert!(super::translate(r#"ym = String(ym).replace(/a/,"");"#).is_err());
}
use super::*;

fn one(s: &str) -> String {
    let (a, _) = translate(s).unwrap();
    a.last().unwrap().expr.clone()
}

#[test]
fn brackets_and_compound_assignments_keep_their_meaning() {
    assert_eq!(one("x = (a + b) * 2;"), "(a + b) * 2");
    assert_eq!(one("x = a - (b - c);"), "a - (b - c)");
    assert_eq!(one("x = a * b + c;"), "a * b + c");
    assert_eq!(
        one("var s = 'n' + a;\ns += ' rows';"),
        "('n' || a) || ' rows'"
    );
    assert_eq!(one("var t = a;\nt *= b + 1;"), "(a) * (b + 1)");
    assert!(translate("t += 1;").is_err());
}

#[test]
fn assignments() {
    assert_eq!(one("var c = a+\" \"+b\n"), "a || ' ' || b");
    assert_eq!(one("var doubled = id * 2;"), "id * 2");
    assert_eq!(
        one("var x;\nx = \"//O[@n='\" + n \n+\"']/L\";"),
        "\"//O[@n='\" || n || \"']/L\""
    );
    assert_eq!(
        one("var a = 金額 * 1.1;\nvar b = Math.round(a);"),
        "round((金額 * 1.1))"
    );
    assert_eq!(
        one("var k = x > 0 ? 'plus' : 'minus';"),
        "case when x > 0 then 'plus' else 'minus' end"
    );
    assert_eq!(
        one("var t = name.toUpperCase().trim();"),
        "trim(upper(name))"
    );
    assert_eq!(one("var v = getVariable('YM', '');"), "'${YM:-}'");
    assert_eq!(
        one("var s = s.substring(0, 3);"),
        "hop_js_substring(s, 0, 3)"
    );
    assert_eq!(
        one("// note\nvar f = a == 1 && !(b != 2);"),
        "a = 1 and not (b <> 2)"
    );
}

#[test]
fn literal_errors_are_rejected_without_disclosing_values() {
    for source in [
        r#"x = "secret-notification"; /* unclosed"#,
        r#"x = "secret-notification"; if (x) {}"#,
        r#"x = "secret-notification"; y = "\uD800";"#,
        r#"x = "secret-notification"; y = "\xQ1";"#,
        r#"x = "secret-notification"; y = "\012";"#,
        r#"x = "secret-notification"; y = "unterminated"#,
        r#"x = "secret-notification"; y = x.match(/(/);"#,
        r#"x = x.match(/secret-notification(/);"#,
    ] {
        let error = translate(source).unwrap_err();
        assert!(!error.contains("secret-notification"), "{error}");
    }
    let (_, notes) = translate(r#"var x = "secret-notification"; var y = x + z;"#).unwrap();
    assert!(!notes.join("\n").contains("secret-notification"));
}

#[test]
fn cr_and_unicode_line_separators_preserve_statement_boundaries() {
    let (a, _) = translate("x = 1;\ry = 2;\u{2028}z = 3;").unwrap();
    assert_eq!(a.len(), 3);
    let error = translate("x = 1;\r// comment\r\nif (x) {}").unwrap_err();
    assert!(error.contains("line 3"), "{error}");
    let (a, _) = translate("x = 1 /* comment\r\n */ y = 2").unwrap();
    assert_eq!(a.len(), 2);
    let error = translate("x = \"a\\\r\nb\";\nif (x) {}").unwrap_err();
    assert!(error.contains("line 3"), "{error}");
}

#[test]
fn what_is_not_translated() {
    for (s, line) in [
        ("var a = 1;\nif (a > 0) { b = 2; }", 2),
        ("var p = java.lang.System.getProperty('x');", 1),
        ("setVariable('X', 'y', 'r');", 1),
        ("var o = new java.io.FileWriter(p);", 1),
    ] {
        let e = translate(s).unwrap_err();
        assert!(e.contains(&format!("line {line}")), "{s}: {e}");
    }
    let (_, notes) = translate("var c = a + b;").unwrap();
    assert!(notes[0].contains("||"), "{notes:?}");
}
