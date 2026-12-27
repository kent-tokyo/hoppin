//! Turns simple Hop JavaScript (Modified JavaScript value) into Hoppin
//! expressions: scripts that assign values (`var c = a + " " + b;`)
//! become `calc` columns. Supported JavaScript string operations use dedicated
//! UTF-16-aware functions; other constructs are reported with their line.

mod lex;
mod parse;
mod status;
use lex::{Tok, lex};
use parse::{E, Parser, quote};
pub use status::{RowStatus, row_status};

/// One script statement, translated: the variable and its expression.
#[derive(Debug, Clone, PartialEq)]
pub struct Assignment {
    pub name: String,
    pub expr: String,
}

/// The assignments of `script`, in order, with earlier variables inlined;
/// notes for translations to check. An error names the line it cannot
/// translate.
pub fn translate(script: &str) -> Result<(Vec<Assignment>, Vec<String>), String> {
    // This Java idiom obtains the time for each row. Restrict the translation
    // to the complete idiom so that unrelated Java statements are never lost.
    static TIMESTAMP: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let timestamp = TIMESTAMP.get_or_init(|| regex::Regex::new(
        r#"(?s)^\s*var\s+([A-Za-z_$][A-Za-z0-9_$]*)\s*=\s*java\.util\.TimeZone\.getTimeZone\(\s*["'](Asia/Tokyo|Asia/Shanghai)["']\s*\)\s*;\s*var\s+([A-Za-z_$][A-Za-z0-9_$]*)\s*=\s*new\s+java\.text\.SimpleDateFormat\(\s*["']yyyy/MM/dd HH:mm:ss\.SSS["']\s*\)\s*;\s*([A-Za-z_$][A-Za-z0-9_$]*)\.setTimeZone\(\s*([A-Za-z_$][A-Za-z0-9_$]*)\s*\)\s*;\s*([A-Za-z_$][A-Za-z0-9_$]*)\s*=\s*([A-Za-z_$][A-Za-z0-9_$]*)\.format\(\s*new\s+java\.util\.Date\(\s*\)\s*\)\s*;?\s*$"#,
    )
    .expect("static timestamp pattern"));
    if let Some(c) = timestamp.captures(script)
        && c[1] == c[5]
        && c[3] == c[4]
        && c[3] == c[7]
        && c[1] != c[3]
        && lex(script).is_ok()
    {
        return Ok((
            vec![Assignment {
                name: c[6].to_owned(),
                expr: format!(
                    "format_date(zoned_time('{}'), 'yyyy/MM/dd HH:mm:ss.SSS')",
                    &c[2]
                ),
            }],
            Vec::new(),
        ));
    }
    let tokens = lex(script)?;
    let mut p = Parser {
        t: tokens,
        i: 0,
        vars: Vec::new(),
        texts: Default::default(),
        notes: Vec::new(),
        depth: 0,
        ops: 0,
    };
    let mut out: Vec<Assignment> = Vec::new();
    loop {
        p.skip_separators();
        if p.peek().is_none() {
            break;
        }
        let line = p.line();
        let declared = p.eat_word("var") || p.eat_word("let") || p.eat_word("const");
        let name = match p.next() {
            Some(Tok::Word(w)) if is_name(&w) => w,
            _ => return Err(unsupported(line)),
        };
        if declared && p.at_separator() {
            // `var x;` alone: declared, assigned later (or never).
            continue;
        }
        // `x += y` and the like, for a variable the script set before.
        let compound = ["+", "-", "*", "/"].into_iter().find(|op| {
            !declared
                && p.peek() == Some(&Tok::Op((*op).into()))
                && p.t
                    .get(p.i + 1)
                    .is_some_and(|(t, _)| *t == Tok::Op("=".into()))
        });
        if compound.is_some() {
            if !p.vars.iter().any(|(n, ..)| *n == name) {
                return Err(unsupported(line));
            }
            p.i += 1;
        }
        if !p.eat(&Tok::Op("=".into())) {
            return Err(unsupported(line));
        }
        let mut e = p.expr().map_err(|_| unsupported(line))?;
        if let Some(op) = compound {
            e = E::Bin(op.into(), Box::new(E::Word(name.clone())), Box::new(e));
        }
        if !p.at_separator() && p.peek().is_some() {
            return Err(unsupported(line));
        }
        let boxed = p.boxed(&e);
        let (text, _) = p.emit(&e).map_err(|m| format!("line {line}: {m}"))?;
        if text.len() > 1_000_000
            || hoppin_engine::expr::parse(&text).is_err_and(|m| m.contains("nested too deeply"))
        {
            return Err(format!(
                "line {line}: the expression of `{name}` is too long to convert; split it into several steps"
            ));
        }
        match p.pieces(&e).map_err(|m| format!("line {line}: {m}"))? {
            Some(pieces) => p.texts.insert(name.clone(), pieces),
            None => p.texts.remove(&name),
        };
        p.vars.retain(|(n, ..)| *n != name);
        p.vars.push((name.clone(), text.clone(), boxed));
        out.retain(|a| a.name != name);
        out.push(Assignment { name, expr: text });
    }
    Ok((out, p.notes))
}

fn unsupported(line: usize) -> String {
    format!(
        "line {line} is not a plain assignment Hoppin can turn into an expression; rewrite the script as `calc` expressions (if / loops / functions / Java calls / setVariable are not translated)"
    )
}

fn is_name(w: &str) -> bool {
    w.chars()
        .next()
        .is_some_and(|c| c.is_alphabetic() || c == '_' || c == '$')
        && !matches!(
            w,
            "if" | "else"
                | "for"
                | "while"
                | "function"
                | "return"
                | "throw"
                | "new"
                | "var"
                | "let"
                | "const"
                | "true"
                | "false"
                | "null"
                | "undefined"
                | "try"
                | "catch"
        )
}

#[cfg(test)]
mod tests {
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

    /// Each `+` used to double the time, and a long line was nested too deep.
    #[test]
    fn long_joined_texts_convert_quickly_and_give_the_same_text() {
        use hoppin_core::data::Value;
        let value = |script: &str| {
            let (out, _) = translate(script).unwrap();
            let text = &out.last().unwrap().expr;
            let e = hoppin_engine::expr::parse(text).unwrap();
            e.value(&[]).unwrap().into_owned()
        };
        let n = 300;
        let line = format!("out = 1 + 2{};", " + ',' + 7 + (1 + 1)".repeat(n));
        let wanted = Value::Text(format!("3{}", ",72".repeat(n)));
        assert_eq!(value(&line), wanted);
        // Statement by statement; the short form and the long form agree.
        let steps = format!(
            "var s = '3';{} out = s;",
            " s += ','; s = s + 7 + 2;".repeat(n)
        );
        assert_eq!(value(&steps), wanted);
        let short = value("out = 'a' + 1 + 2 + null + true;");
        let long = value(&format!(
            "out = 'a' + 1 + 2 + null + true{};",
            " + ''".repeat(40)
        ));
        assert_eq!(short, long);
        // Numbers cannot be regrouped: a clear refusal, not a broken file.
        let sum = format!("out = a{};", " + b".repeat(300));
        assert!(translate(&sum).unwrap_err().contains("too long"));
        assert!(translate(&format!("a = 'x';{}", " a = a + a;".repeat(60))).is_err());
        assert!(translate(&format!("a = b;{}", " a = a + a;".repeat(60))).is_err());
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
        let mut too_many = "var i = rowMeta.indexOfValue('ym'); if (row[i] == null) pipeline_Status = SKIP_PIPELINE;".to_string();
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
        let f = |n: &str| format!("hop_empty_to_null({n})");
        let (a, b, c) = (f("a"), f("b"), f("c"));
        assert_eq!(
            one("x = (a + b) * 2;"),
            format!("hop_js('mul', hop_js('add', {a}, {b}), 2)")
        );
        assert_eq!(
            one("x = a - (b - c);"),
            format!("hop_js('sub', {a}, hop_js('sub', {b}, {c}))")
        );
        assert_eq!(
            one("x = a * b + c;"),
            format!("hop_js('add', hop_js('mul', {a}, {b}), {c})")
        );
        assert_eq!(
            one("var s = 'n' + a;\ns += ' rows';"),
            format!("hop_js('add', hop_js('add', 'n', {a}), ' rows')")
        );
        assert_eq!(
            one("var t = a;\nt *= b + 1;"),
            format!("hop_js('mul', {a}, hop_js('add', {b}, 1))")
        );
        assert!(translate("t += 1;").is_err());
    }

    #[test]
    fn assignments() {
        let f = |n: &str| format!("hop_empty_to_null({n})");
        assert_eq!(
            one("var c = a+\" \"+b\n"),
            format!("hop_js('add', hop_js('add', {}, ' '), {})", f("a"), f("b"))
        );
        assert_eq!(
            one("var doubled = id * 2;"),
            format!("hop_js('mul', {}, 2)", f("id"))
        );
        assert_eq!(
            one("var a = 金額 * 1.1;\nvar b = Math.round(a);"),
            format!("hop_js('round', hop_js('mul', {}, 1.1))", f("金額"))
        );
        assert_eq!(
            one("var k = x > 0 ? 'plus' : 'minus';"),
            format!(
                "case when hop_js('gt', {}, 0) then 'plus' else 'minus' end",
                f("x")
            )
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
        // A field is true when it is not empty, and two fields are never
        // equal unless both are empty.
        assert_eq!(
            one("// note\nvar f = a == b && !c;"),
            format!(
                "hop_js('and', hop_js('eq', {}, {}, 3), not (hop_js('truthy', {}, 1)), 0)",
                f("a"),
                f("b"),
                f("c")
            )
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
    }
}
