//! Turns simple Hop JavaScript (Modified JavaScript value) into Hoppin
//! expressions: scripts that assign values (`var c = a + " " + b;`)
//! become `calc` columns. Supported JavaScript string operations use dedicated
//! UTF-16-aware functions; other constructs are reported with their line.

mod lex;
mod parse;
mod status;
mod truth;
use lex::{Tok, lex};
use parse::{E, Parser, quote};
pub use status::{RowStatus, row_status};
pub(crate) use truth::truth_tested;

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
#[path = "../tests/unit/js_tests.rs"]
mod tests;
