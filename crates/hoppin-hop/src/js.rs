//! Turns simple Hop JavaScript (Modified JavaScript value) into Hoppin
//! expressions: scripts that assign values (`var c = a + " " + b;`)
//! become `calc` columns. Supported JavaScript string operations use dedicated
//! UTF-16-aware functions; other constructs are reported with their line.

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
        notes: Vec::new(),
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
        if !p.eat(&Tok::Op("=".into())) {
            return Err(unsupported(line));
        }
        let e = p.expr().map_err(|_| unsupported(line))?;
        if !p.at_separator() && p.peek().is_some() {
            return Err(unsupported(line));
        }
        let (text, _) = p.emit(&e).map_err(|m| format!("line {line}: {m}"))?;
        p.vars.retain(|(n, _)| *n != name);
        p.vars.push((name.clone(), text.clone()));
        out.retain(|a| a.name != name);
        out.push(Assignment { name, expr: text });
    }
    Ok((out, p.notes))
}

/// A restricted row-status script. Unknown operations are never discarded.
#[derive(Debug, PartialEq, Eq)]
pub struct RowStatus {
    pub cases: Vec<(String, String)>,
    pub otherwise: String,
    pub string_fields: Vec<String>,
}

/// Parse a complete rowMeta lookup and conditional status script. Predicates
/// intentionally cover only null checks so JavaScript coercion cannot change
/// the meaning of mixed-type business data.
pub fn row_status(script: &str) -> Result<Option<RowStatus>, String> {
    let tokens = lex(script)?;
    if !tokens
        .iter()
        .any(|(t, _)| matches!(t, Tok::Word(w) if w == "pipeline_Status"))
    {
        return Ok(None);
    }
    // The general lexer has not decoded every JavaScript escape or validated
    // block comments. Reject them here rather than infer a different column or
    // hide additional code after an unterminated comment.
    if script.contains('\\') || script.contains("/*") {
        return Err("row status: escapes and block comments are not supported".into());
    }
    let mut p = Parser {
        t: tokens,
        i: 0,
        vars: Vec::new(),
        notes: Vec::new(),
    };
    let mut fields: Vec<(String, String)> = Vec::new();
    p.skip_separators();
    while p.eat_word("var") || p.eat_word("let") || p.eat_word("const") {
        let Some(Tok::Word(variable)) = p.next() else {
            return Err("row status: expected a lookup variable".into());
        };
        if !is_name(&variable)
            || matches!(
                variable.as_str(),
                "row"
                    | "rowMeta"
                    | "pipeline_Status"
                    | "CONTINUE_PIPELINE"
                    | "SKIP_PIPELINE"
                    | "ERROR_PIPELINE"
            )
            || variable.starts_with("__hoppin_row_field_")
            || fields.iter().any(|(name, _)| name == &variable)
            || !p.eat_op("=")
            || !p.eat_word("rowMeta")
            || !p.eat_op(".")
            || !p.eat_word("indexOfValue")
            || !p.eat_op("(")
        {
            return Err("row status: expected a distinct rowMeta.indexOfValue lookup".into());
        }
        let Some(Tok::Str(field)) = p.next() else {
            return Err("row status: column name must be a fixed string".into());
        };
        if field.is_empty()
            || field.contains('`')
            || field.contains("${")
            || !p.eat_op(")")
            || !p.at_separator()
        {
            return Err("row status: invalid or unsupported column name".into());
        }
        fields.push((variable, field));
        p.skip_separators();
    }
    if fields.is_empty() || !p.eat_word("if") || !p.eat_op("(") {
        return Err("row status: expected rowMeta lookups followed by if".into());
    }
    // Map row[lookup] to a column token before parsing the boolean expression.
    let mut rewritten = Vec::new();
    while let Some((tok, line)) = p.t.get(p.i).cloned() {
        if tok == Tok::Word("row".into()) {
            let slice =
                p.t.get(p.i..p.i + 4)
                    .ok_or("row status: incomplete row reference")?;
            let [
                (_, _),
                (Tok::Op(open), _),
                (Tok::Word(index), _),
                (Tok::Op(close), _),
            ] = slice
            else {
                return Err("row status: expected row[lookup]".into());
            };
            let field_index = fields
                .iter()
                .position(|(name, _)| name == index)
                .ok_or("row status: unknown row lookup")?;
            if open != "[" || close != "]" {
                return Err("row status: expected row[lookup]".into());
            }
            rewritten.push((Tok::Word(format!("__hoppin_row_field_{field_index}")), line));
            p.i += 4;
        } else {
            if matches!(&tok, Tok::Word(name) if name.starts_with("__hoppin_row_field_")) {
                return Err("row status: reserved internal variable name".into());
            }
            rewritten.push((tok, line));
            p.i += 1;
        }
    }
    p.t = rewritten;
    p.i = 0;
    if p.t
        .iter()
        .any(|(t, _)| matches!(t, Tok::Word(w) if w == "undefined"))
    {
        return Err("row status: undefined comparisons are not supported".into());
    }
    fn condition(
        e: &E,
        fields: &[(String, String)],
        string_fields: &mut Vec<String>,
    ) -> Result<String, String> {
        match e {
            E::Bin(op, a, b) if op == "&&" || op == "||" => Ok(format!(
                "({}) {} ({})",
                condition(a, fields, string_fields)?,
                if op == "&&" { "and" } else { "or" },
                condition(b, fields, string_fields)?
            )),
            E::Not(value) => Ok(format!(
                "not ({})",
                condition(value, fields, string_fields)?
            )),
            E::Bin(op, a, b) if matches!(op.as_str(), "==" | "!=" | "===" | "!==") => {
                let (field, constant) = match (&**a, &**b) {
                    (E::Word(field), value @ (E::Lit("null") | E::Str(_))) => (field, value),
                    (value @ (E::Lit("null") | E::Str(_)), E::Word(field)) => (field, value),
                    _ => return Err(
                        "row status: only column/null or column/string comparisons are supported"
                            .into(),
                    ),
                };
                let field_index = field
                    .strip_prefix("__hoppin_row_field_")
                    .and_then(|value| value.parse::<usize>().ok())
                    .filter(|index| *index < fields.len())
                    .ok_or("row status: condition must use row[lookup]")?;
                let field = &fields[field_index].1;
                // Column names were checked for backticks above. Always quote
                // them, including numeric or keyword-only names.
                let col = format!("`{field}`");
                let negative = op == "!=" || op == "!==";
                match constant {
                    E::Lit("null") => Ok(format!(
                        "{col} is {}null",
                        if negative { "not " } else { "" }
                    )),
                    E::Str(value) => {
                        if value.contains("${") {
                            return Err(
                                "row status: variables inside text literals are not supported"
                                    .into(),
                            );
                        }
                        if !string_fields.contains(field) {
                            string_fields.push(field.clone());
                        }
                        let eq = format!("({col} is not null and {col} = {})", quote(value)?);
                        if negative {
                            Ok(format!("not {eq}"))
                        } else {
                            Ok(eq)
                        }
                    }
                    _ => unreachable!(),
                }
            }
            _ => Err("row status: unsupported condition".into()),
        }
    }
    fn status(p: &mut Parser) -> Result<String, String> {
        p.skip_separators();
        let braced = p.eat_op("{");
        p.skip_separators();
        if !p.eat_word("pipeline_Status") || !p.eat_op("=") {
            return Err("row status: expected a status assignment".into());
        }
        let value = match p.next() {
            Some(Tok::Word(value)) => match value.as_str() {
                "CONTINUE_PIPELINE" => "continue",
                "SKIP_PIPELINE" => "skip",
                "ERROR_PIPELINE" => "error",
                _ => return Err("row status: unsupported status".into()),
            },
            _ => return Err("row status: expected a status value".into()),
        };
        p.skip_separators();
        if braced && !p.eat_op("}") {
            return Err("row status: expected the end of the status block".into());
        }
        p.skip_separators();
        Ok(value.into())
    }
    let mut cases = Vec::new();
    let mut string_fields = Vec::new();
    let otherwise = loop {
        let expression = p.expr().map_err(|_| "row status: unsupported condition")?;
        if !p.eat_op(")") {
            return Err("row status: condition is not closed".into());
        }
        let condition = condition(&expression, &fields, &mut string_fields)?;
        cases.push((condition, status(&mut p)?));
        if cases.len() > 64 {
            return Err("row status: at most 64 conditions are supported".into());
        }
        if !p.eat_word("else") {
            break "continue".to_string();
        }
        p.skip_separators();
        if p.eat_word("if") {
            if !p.eat_op("(") {
                return Err("row status: expected ( after else if".into());
            }
        } else {
            break status(&mut p)?;
        }
    };
    if p.peek().is_some() {
        return Err("row status: additional script statements are not translated".into());
    }
    Ok(Some(RowStatus {
        cases,
        otherwise,
        string_fields,
    }))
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

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Word(String),
    Num(String),
    Str(String),
    Regex(String, bool),
    Op(String),
    /// `;` or a line break.
    Sep,
}

fn lex(s: &str) -> Result<Vec<(Tok, usize)>, String> {
    let c: Vec<char> = s.chars().collect();
    let mut out = Vec::new();
    let (mut i, mut line) = (0, 1);
    // A line break ends a statement only when the statement looks done.
    while i < c.len() {
        let ch = c[i];
        if matches!(ch, '\n' | '\r' | '\u{2028}' | '\u{2029}') {
            out.push((Tok::Sep, line));
            line += 1;
            i += 1;
            if ch == '\r' && c.get(i) == Some(&'\n') {
                i += 1;
            }
        } else if ch.is_whitespace() {
            i += 1;
        } else if ch == '/' && c.get(i + 1) == Some(&'/') {
            while i < c.len() && !matches!(c[i], '\n' | '\r' | '\u{2028}' | '\u{2029}') {
                i += 1;
            }
        } else if ch == '/' && c.get(i + 1) == Some(&'*') {
            i += 2;
            while i < c.len() && !(c[i] == '*' && c.get(i + 1) == Some(&'/')) {
                if matches!(c[i], '\n' | '\r' | '\u{2028}' | '\u{2029}') {
                    out.push((Tok::Sep, line));
                    line += 1;
                    if c[i] == '\r' && c.get(i + 1) == Some(&'\n') {
                        i += 1;
                    }
                }
                i += 1;
            }
            if i + 1 >= c.len() {
                return Err(format!(
                    "line {line}: JavaScript block comment is not closed"
                ));
            }
            i += 2;
        } else if ch == '/'
            && matches!(out.last(), Some((Tok::Op(op), _)) if op == "(" || op == ",")
        {
            i += 1;
            let mut pattern = String::new();
            let mut in_class = false;
            while i < c.len()
                && !matches!(c[i], '\n' | '\r' | '\u{2028}' | '\u{2029}')
                && (c[i] != '/' || in_class)
            {
                match c[i] {
                    '\\' if i + 1 < c.len() => {
                        i += 1;
                        match c[i] {
                            '/' => pattern.push('/'),
                            'd' => pattern.push_str(if in_class { "0-9" } else { "[0-9]" }),
                            'n' | 'r' | 't' | '.' | '$' | '[' | ']' | '(' | ')' | '-' | '\\' => {
                                pattern.push('\\');
                                pattern.push(c[i]);
                            }
                            _ => {
                                return Err(format!(
                                    "line {line}: unsupported JavaScript regex escape"
                                ));
                            }
                        }
                    }
                    '[' => {
                        in_class = true;
                        pattern.push('[');
                    }
                    ']' => {
                        in_class = false;
                        pattern.push(']');
                    }
                    c => pattern.push(c),
                }
                i += 1;
            }
            if c.get(i) != Some(&'/') {
                return Err(format!("line {line}: regex literal is not closed"));
            }
            i += 1;
            let global = c.get(i) == Some(&'g');
            if global {
                i += 1;
            }
            if c.get(i).is_some_and(char::is_ascii_alphabetic) || pattern.contains("(?") {
                return Err(format!(
                    "line {line}: regex flags or special groups are not translated"
                ));
            }
            regex::Regex::new(&pattern)
                .map_err(|_| format!("line {line}: invalid or unsupported regex"))?;
            out.push((Tok::Regex(pattern, global), line));
        } else if ch == '"' || ch == '\'' {
            let (value, next, next_line) = js_string(&c, i, line)?;
            out.push((Tok::Str(value), line));
            i = next;
            line = next_line;
        } else if ch.is_ascii_digit()
            || (ch == '.' && c.get(i + 1).is_some_and(char::is_ascii_digit))
        {
            let start = i;
            while i < c.len() && (c[i].is_ascii_digit() || c[i] == '.') {
                i += 1;
            }
            out.push((Tok::Num(c[start..i].iter().collect()), line));
        } else if ch.is_alphabetic() || ch == '_' || ch == '$' {
            let start = i;
            while i < c.len() && (c[i].is_alphanumeric() || c[i] == '_' || c[i] == '$') {
                i += 1;
            }
            out.push((Tok::Word(c[start..i].iter().collect()), line));
        } else if ch == ';' {
            out.push((Tok::Sep, line));
            i += 1;
        } else {
            let three: String = c[i..(i + 3).min(c.len())].iter().collect();
            let two: String = c[i..(i + 2).min(c.len())].iter().collect();
            let op = if ["===", "!=="].contains(&three.as_str()) {
                three
            } else if ["==", "!=", "<=", ">=", "&&", "||"].contains(&two.as_str()) {
                two
            } else {
                ch.to_string()
            };
            i += op.chars().count();
            out.push((Tok::Op(op), line));
        }
    }
    // Join lines that continue an expression (a line ending or starting
    // with an operator).
    let mut joined: Vec<(Tok, usize)> = Vec::new();
    for (k, (t, l)) in out.iter().enumerate() {
        if *t == Tok::Sep {
            let prev_op = matches!(joined.last(), Some((Tok::Op(o), _)) if o != ")" && o != "]");
            let next_op = out[k + 1..]
                .iter()
                .find(|(t, _)| *t != Tok::Sep)
                .is_some_and(|(t, _)| matches!(t, Tok::Op(o) if o != "(" && o != "!" && o != "["));
            if prev_op || next_op {
                continue;
            }
        }
        joined.push((t.clone(), *l));
    }
    Ok(joined)
}

#[derive(Debug, Clone)]
enum E {
    Num(String),
    Str(String),
    Regex(String, bool),
    Word(String),
    Lit(&'static str),
    Call(String, Vec<E>),
    Method(Box<E>, String, Vec<E>),
    Prop(Box<E>, String),
    Not(Box<E>),
    Neg(Box<E>),
    Bin(String, Box<E>, Box<E>),
    Cond(Box<E>, Box<E>, Box<E>),
}

struct Parser {
    t: Vec<(Tok, usize)>,
    i: usize,
    /// Variables assigned so far, with their expressions.
    vars: Vec<(String, String)>,
    notes: Vec<String>,
}

impl Parser {
    fn peek(&self) -> Option<&Tok> {
        self.t.get(self.i).map(|(t, _)| t)
    }
    fn line(&self) -> usize {
        self.t.get(self.i).map_or(0, |(_, l)| *l)
    }
    fn next(&mut self) -> Option<Tok> {
        let t = self.peek().cloned();
        self.i += 1;
        t
    }
    fn eat(&mut self, t: &Tok) -> bool {
        if self.peek() == Some(t) {
            self.i += 1;
            true
        } else {
            false
        }
    }
    fn eat_op(&mut self, o: &str) -> bool {
        self.eat(&Tok::Op(o.into()))
    }
    fn eat_word(&mut self, w: &str) -> bool {
        self.eat(&Tok::Word(w.into()))
    }
    fn at_separator(&self) -> bool {
        matches!(self.peek(), Some(Tok::Sep) | None)
    }
    fn skip_separators(&mut self) {
        while self.eat(&Tok::Sep) {}
    }

    fn expr(&mut self) -> Result<E, ()> {
        let c = self.binary(0)?;
        if self.eat_op("?") {
            let a = self.expr()?;
            if !self.eat_op(":") {
                return Err(());
            }
            let b = self.expr()?;
            return Ok(E::Cond(Box::new(c), Box::new(a), Box::new(b)));
        }
        Ok(c)
    }

    fn binary(&mut self, min: u8) -> Result<E, ()> {
        let mut left = self.unary()?;
        while let Some(Tok::Op(o)) = self.peek().cloned() {
            let prec = match o.as_str() {
                "||" => 1,
                "&&" => 2,
                "==" | "!=" | "===" | "!==" => 3,
                "<" | ">" | "<=" | ">=" => 4,
                "+" | "-" => 5,
                "*" | "/" | "%" => 6,
                _ => break,
            };
            if prec < min {
                break;
            }
            self.i += 1;
            let right = self.binary(prec + 1)?;
            left = E::Bin(o, Box::new(left), Box::new(right));
        }
        Ok(left)
    }

    fn unary(&mut self) -> Result<E, ()> {
        if self.eat_op("!") {
            return Ok(E::Not(Box::new(self.unary()?)));
        }
        if self.eat_op("-") {
            return Ok(E::Neg(Box::new(self.unary()?)));
        }
        let mut e = self.primary()?;
        while self.eat_op(".") {
            let Some(Tok::Word(m)) = self.next() else {
                return Err(());
            };
            if self.eat_op("(") {
                e = E::Method(Box::new(e), m, self.args()?);
            } else {
                e = E::Prop(Box::new(e), m);
            }
        }
        Ok(e)
    }

    fn args(&mut self) -> Result<Vec<E>, ()> {
        let mut v = Vec::new();
        if self.eat_op(")") {
            return Ok(v);
        }
        loop {
            v.push(self.expr()?);
            if self.eat_op(")") {
                return Ok(v);
            }
            if !self.eat_op(",") {
                return Err(());
            }
        }
    }

    fn primary(&mut self) -> Result<E, ()> {
        match self.next() {
            Some(Tok::Num(n)) => Ok(E::Num(n)),
            Some(Tok::Str(s)) => Ok(E::Str(s)),
            Some(Tok::Regex(pattern, global)) => Ok(E::Regex(pattern, global)),
            Some(Tok::Op(o)) if o == "(" => {
                let e = self.expr()?;
                if self.eat_op(")") { Ok(e) } else { Err(()) }
            }
            Some(Tok::Word(w)) => match w.as_str() {
                "true" => Ok(E::Lit("true")),
                "false" => Ok(E::Lit("false")),
                "null" | "undefined" => Ok(E::Lit("null")),
                "new" | "function" => Err(()),
                _ if self.eat_op("(") => Ok(E::Call(w, self.args()?)),
                _ => Ok(E::Word(w)),
            },
            _ => Err(()),
        }
    }

    fn emit_condition(&mut self, e: &E) -> Result<String, String> {
        match e {
            E::Method(value, name, args) if name == "match" => {
                let [E::Regex(pattern, false)] = args.as_slice() else {
                    return Err("a match condition needs a supported regex literal".into());
                };
                Ok(format!(
                    "regex_match({}, {})",
                    self.emit(value)?.0,
                    quote(pattern)?
                ))
            }
            E::Bin(op, a, b) if op == "&&" || op == "||" => Ok(format!(
                "({}) {} ({})",
                self.emit_condition(a)?,
                if op == "&&" { "and" } else { "or" },
                self.emit_condition(b)?
            )),
            E::Not(a) => Ok(format!("not ({})", self.emit_condition(a)?)),
            _ => self.emit(e).map(|(text, _)| text),
        }
    }

    /// Hoppin text for `e`, and whether it is text (for `+`).
    fn emit(&mut self, e: &E) -> Result<(String, bool), String> {
        Ok(match e {
            E::Num(n) => (n.clone(), false),
            E::Str(s) => (quote(s)?, true),
            E::Regex(_, _) => {
                return Err("a regex literal is supported only in a match condition".into());
            }
            E::Lit(l) => (l.to_string(), false),
            E::Word(w) => match self.vars.iter().find(|(n, _)| n == w) {
                Some((_, x)) => (format!("({x})"), false),
                None => (column(w), false),
            },
            E::Not(x) => (format!("not ({})", self.emit(x)?.0), false),
            E::Neg(x) => (format!("-({})", self.emit(x)?.0), false),
            E::Cond(c, a, b) => {
                let (a, at) = self.emit(a)?;
                let (b, bt) = self.emit(b)?;
                (
                    format!(
                        "case when {} then {a} else {b} end",
                        self.emit_condition(c)?
                    ),
                    at || bt,
                )
            }
            E::Bin(o, a, b) => {
                if matches!(o.as_str(), "==" | "!=")
                    && (matches!(**a, E::Lit("null")) || matches!(**b, E::Lit("null")))
                {
                    let value = if matches!(**a, E::Lit("null")) { b } else { a };
                    return Ok((
                        format!(
                            "{} is {}null",
                            self.emit(value)?.0,
                            if o == "!=" { "not " } else { "" }
                        ),
                        false,
                    ));
                }
                let (x, xt) = self.emit(a)?;
                let (y, yt) = self.emit(b)?;
                let op = match o.as_str() {
                    "+" if xt || yt => "||",
                    "+" => {
                        if !matches!(**a, E::Num(_)) && !matches!(**b, E::Num(_)) {
                            self.notes.push(
                                "`+` adds numbers; if the values are text, join them with ||"
                                    .into(),
                            );
                        }
                        "+"
                    }
                    "==" | "===" => "=",
                    "!=" | "!==" => "<>",
                    "&&" => "and",
                    "||" => "or",
                    other => other,
                };
                (format!("{x} {op} {y}"), op == "||")
            }
            E::Prop(x, p) if p == "length" => {
                (format!("hop_js_length({})", self.emit(x)?.0), false)
            }
            E::Method(x, m, args) => {
                let (s, _) = self.emit(x)?;
                if m == "replace"
                    && let [E::Regex(pattern, global), E::Str(replacement)] = args.as_slice()
                    && replacement.is_empty()
                    && ((*global && pattern == ",") || (!global && pattern == r"\.0$"))
                {
                    return Ok((format!("regex_replace({s}, {}, '')", quote(pattern)?), true));
                }
                let a = args
                    .iter()
                    .map(|a| self.emit(a).map(|r| r.0))
                    .collect::<Result<Vec<_>, _>>()?;
                match (m.as_str(), a.as_slice()) {
                    ("toUpperCase", []) => (format!("upper({s})"), true),
                    ("toLowerCase", []) => (format!("lower({s})"), true),
                    ("trim", []) => (format!("trim({s})"), true),
                    ("toString", []) => (format!("to_text({s})"), true),
                    ("replace", [from, to]) if matches!(args[0], E::Str(_)) => {
                        (format!("hop_js_replace({s}, {from}, {to})"), true)
                    }
                    ("substring" | "slice" | "charAt", _)
                        if a.len() <= if m == "charAt" { 1 } else { 2 } =>
                    {
                        let f = match m.as_str() {
                            "substring" => "hop_js_substring",
                            "slice" => "hop_js_slice",
                            _ => "hop_js_char_at",
                        };
                        (
                            format!(
                                "{f}({s}{})",
                                a.iter().map(|x| format!(", {x}")).collect::<String>()
                            ),
                            true,
                        )
                    }
                    ("indexOf" | "lastIndexOf" | "includes" | "startsWith" | "endsWith", _)
                        if (1..=2).contains(&a.len()) =>
                    {
                        let f = match m.as_str() {
                            "indexOf" => "hop_js_index_of",
                            "lastIndexOf" => "hop_js_last_index_of",
                            "includes" => "hop_js_includes",
                            "startsWith" => "hop_js_starts_with",
                            _ => "hop_js_ends_with",
                        };
                        (
                            format!(
                                "{f}({s}{})",
                                a.iter().map(|x| format!(", {x}")).collect::<String>()
                            ),
                            false,
                        )
                    }
                    _ => {
                        if let E::Word(obj) = &**x
                            && obj == "Math"
                        {
                            return self.math(m, &a);
                        }
                        return Err(format!("`.{m}()` is not translated; rewrite it"));
                    }
                }
            }
            E::Call(f, args) => {
                let a = args
                    .iter()
                    .map(|a| self.emit(a).map(|r| r.0))
                    .collect::<Result<Vec<_>, _>>()?;
                let one = |name: &str| -> Result<String, String> {
                    match a.as_slice() {
                        [x] => Ok(format!("{name}({x})")),
                        _ => Err(format!(
                            "{f}() with {} arguments is not translated",
                            a.len()
                        )),
                    }
                };
                match f.as_str() {
                    "upper" => (one("upper")?, true),
                    "lower" => (one("lower")?, true),
                    "trim" => (one("trim")?, true),
                    "ltrim" | "rtrim" => (one(f)?, true),
                    "String" => match a.as_slice() {
                        [x] => (
                            format!("case when {x} is null then 'null' else to_text({x}) end"),
                            true,
                        ),
                        _ => return Err("String needs one argument".into()),
                    },
                    "num2str" => match a.as_slice() {
                        [x] => (format!("to_text({x})"), true),
                        _ => return Err(
                            "num2str with a format is not translated; use to_text or format_date"
                                .into(),
                        ),
                    },
                    "str2num" | "Number" | "parseFloat" | "parseInt" => (one("to_number")?, false),
                    "isNull" => match a.as_slice() {
                        [x] => (format!("{x} is null"), false),
                        _ => return Err("isNull takes one value".into()),
                    },
                    "replace" if a.len() == 3 => {
                        (format!("replace({}, {}, {})", a[0], a[1], a[2]), true)
                    }
                    "getVariable" => match args.as_slice() {
                        [E::Str(n)] => (quote(&format!("${{{n}}}"))?, true),
                        [E::Str(n), E::Str(d)] => (quote(&format!("${{{n}:-{d}}}"))?, true),
                        _ => return Err("getVariable needs a fixed name".into()),
                    },
                    _ => return Err(format!("the function {f}() is not translated; rewrite it")),
                }
            }
            E::Prop(_, p) => return Err(format!("`.{p}` is not translated; rewrite it")),
        })
    }

    fn math(&mut self, m: &str, a: &[String]) -> Result<(String, bool), String> {
        let f = match m {
            "round" => {
                self.notes.push(
                    "Math.round rounds .5 up (toward +∞); Hoppin's round rounds away from zero, which differs for negative values".into(),
                );
                "round"
            }
            "floor" => "floor",
            "ceil" => "ceil",
            "abs" => "abs",
            _ => return Err(format!("Math.{m}() is not translated; rewrite it")),
        };
        match a {
            [x] => Ok((format!("{f}({x})"), false)),
            _ => Err(format!("Math.{m}() takes one value")),
        }
    }
}

/// Decode a JavaScript string literal without silently changing its value.
/// Hoppin strings are UTF-8, so unmatched JavaScript surrogate code units
/// cannot be represented and are rejected.
fn js_string(c: &[char], start: usize, mut line: usize) -> Result<(String, usize, usize), String> {
    let delimiter = c[start];
    let mut i = start + 1;
    let mut units = Vec::<u16>::new();
    let hex = |start: usize, count: usize, line: usize| -> Result<u16, String> {
        let mut value = 0u16;
        for j in start..start + count {
            let digit = c
                .get(j)
                .and_then(|v| v.to_digit(16))
                .ok_or_else(|| format!("line {line}: invalid JavaScript hexadecimal escape"))?;
            value = value * 16 + digit as u16;
        }
        Ok(value)
    };
    while let Some(&ch) = c.get(i) {
        if ch == delimiter {
            let value = String::from_utf16(&units).map_err(|_| {
                format!("line {line}: JavaScript string has an unpaired UTF-16 surrogate")
            })?;
            return Ok((value, i + 1, line));
        }
        if matches!(ch, '\n' | '\r' | '\u{2028}' | '\u{2029}') {
            return Err(format!("line {line}: a text value is not closed"));
        }
        if ch != '\\' {
            units.extend(ch.encode_utf16(&mut [0; 2]).iter().copied());
            i += 1;
            continue;
        }
        i += 1;
        let Some(&escaped) = c.get(i) else {
            return Err(format!("line {line}: a text value is not closed"));
        };
        match escaped {
            '\n' => {
                line += 1;
                i += 1;
            }
            '\r' => {
                line += 1;
                i += 1;
                if c.get(i) == Some(&'\n') {
                    i += 1;
                }
            }
            '\u{2028}' | '\u{2029}' => {
                line += 1;
                i += 1;
            }
            'x' => {
                units.push(hex(i + 1, 2, line)?);
                i += 3;
            }
            'u' => {
                units.push(hex(i + 1, 4, line)?);
                i += 5;
            }
            '0' if !c.get(i + 1).is_some_and(char::is_ascii_digit) => {
                units.push(0);
                i += 1;
            }
            '0'..='9' => {
                return Err(format!(
                    "line {line}: legacy octal or decimal escape is not translated"
                ));
            }
            'n' | 'r' | 't' | 'b' | 'f' | 'v' => {
                units.push(match escaped {
                    'n' => 10,
                    'r' => 13,
                    't' => 9,
                    'b' => 8,
                    'f' => 12,
                    _ => 11,
                });
                i += 1;
            }
            other => {
                units.extend(other.encode_utf16(&mut [0; 2]).iter().copied());
                i += 1;
            }
        }
    }
    Err(format!("line {line}: a text value is not closed"))
}

fn quote(s: &str) -> Result<String, String> {
    if !s.contains('\'') {
        Ok(format!("'{s}'"))
    } else if !s.contains('"') {
        Ok(format!("\"{s}\""))
    } else {
        Ok(format!("'{}'", s.replace('\'', "''")))
    }
}

/// A column name; with backquotes when it is not a plain name.
fn column(w: &str) -> String {
    if w.chars().all(|c| c.is_alphanumeric() || c == '_') {
        w.to_string()
    } else {
        format!("`{w}`")
    }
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
}
