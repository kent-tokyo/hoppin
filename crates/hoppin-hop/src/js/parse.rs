//! Expressions of a script, translated to Hoppin expressions.

use super::*;

#[derive(Debug, Clone)]
pub(super) enum E {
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

pub(super) struct Parser {
    pub(super) t: Vec<(Tok, usize)>,
    pub(super) i: usize,
    /// Variables assigned so far, with their expressions and whether each
    /// still holds a field (an object, to JavaScript).
    pub(super) vars: Vec<(String, String, bool)>,
    pub(super) notes: Vec<String>,
}

impl Parser {
    pub(super) fn peek(&self) -> Option<&Tok> {
        self.t.get(self.i).map(|(t, _)| t)
    }
    pub(super) fn line(&self) -> usize {
        self.t.get(self.i).map_or(0, |(_, l)| *l)
    }
    pub(super) fn next(&mut self) -> Option<Tok> {
        let t = self.peek().cloned();
        self.i += 1;
        t
    }
    pub(super) fn eat(&mut self, t: &Tok) -> bool {
        if self.peek() == Some(t) {
            self.i += 1;
            true
        } else {
            false
        }
    }
    pub(super) fn eat_op(&mut self, o: &str) -> bool {
        self.eat(&Tok::Op(o.into()))
    }
    pub(super) fn eat_word(&mut self, w: &str) -> bool {
        self.eat(&Tok::Word(w.into()))
    }
    pub(super) fn at_separator(&self) -> bool {
        matches!(self.peek(), Some(Tok::Sep) | None)
    }
    pub(super) fn skip_separators(&mut self) {
        while self.eat(&Tok::Sep) {}
    }

    pub(super) fn expr(&mut self) -> Result<E, ()> {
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

    pub(super) fn binary(&mut self, min: u8) -> Result<E, ()> {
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

    pub(super) fn unary(&mut self) -> Result<E, ()> {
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

    pub(super) fn args(&mut self) -> Result<Vec<E>, ()> {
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

    pub(super) fn primary(&mut self) -> Result<E, ()> {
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

    /// Whether `e` is a field's value itself, which JavaScript holds as an
    /// object: always true when not empty, and never `===` a plain value.
    pub(super) fn boxed(&self, e: &E) -> bool {
        match e {
            E::Word(w) => self
                .vars
                .iter()
                .find(|(n, ..)| n == w)
                .is_none_or(|(.., boxed)| *boxed),
            _ => false,
        }
    }

    /// The text of `e` as an operand: Hop reads an empty field as null.
    fn operand(&mut self, e: &E) -> Result<String, String> {
        let (text, _) = self.emit(e)?;
        Ok(if self.boxed(e) {
            format!("hop_empty_to_null({text})")
        } else {
            text
        })
    }

    pub(super) fn emit_condition(&mut self, e: &E) -> Result<String, String> {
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
            E::Bin(op, ..) if is_comparison(op) => self.emit(e).map(|(text, _)| text),
            E::Lit("true" | "false") => self.emit(e).map(|(text, _)| text),
            _ => {
                let boxed = u8::from(self.boxed(e));
                Ok(format!("hop_js('truthy', {}, {boxed})", self.operand(e)?))
            }
        }
    }

    /// Hoppin text for `e`, and whether it is text (for `+`). The operators
    /// become `hop_js` calls, which follow JavaScript's rules.
    pub(super) fn emit(&mut self, e: &E) -> Result<(String, bool), String> {
        Ok(match e {
            E::Num(n) => (n.clone(), false),
            E::Str(s) => (quote(s)?, true),
            E::Regex(_, _) => {
                return Err("a regex literal is supported only in a match condition".into());
            }
            E::Lit(l) => (l.to_string(), false),
            E::Word(w) => match self.vars.iter().find(|(n, ..)| n == w) {
                Some((_, x, _)) => (x.clone(), false),
                None => (column(w), false),
            },
            E::Not(x) => (format!("not ({})", self.emit_condition(x)?), false),
            E::Neg(x) => match &**x {
                E::Num(n) => (format!("-{n}"), false),
                _ => (format!("hop_js('neg', {})", self.operand(x)?), false),
            },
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
                if matches!(o.as_str(), "==" | "!=" | "===" | "!==")
                    && (matches!(**a, E::Lit("null")) || matches!(**b, E::Lit("null")))
                {
                    let value = if matches!(**a, E::Lit("null")) { b } else { a };
                    return Ok((
                        format!(
                            "{} is {}null",
                            self.operand(value)?,
                            if o.starts_with('!') { "not " } else { "" }
                        ),
                        false,
                    ));
                }
                let flags = u8::from(self.boxed(a)) + 2 * u8::from(self.boxed(b));
                let left_boxed = u8::from(self.boxed(a));
                let (_, xt) = self.emit(a)?;
                let (_, yt) = self.emit(b)?;
                let (x, y) = (self.operand(a)?, self.operand(b)?);
                let name = match o.as_str() {
                    "+" => "add",
                    "-" => "sub",
                    "*" => "mul",
                    "/" => "div",
                    "%" => "mod",
                    "==" => "eq",
                    "===" => "seq",
                    "!=" => "ne",
                    "!==" => "sne",
                    "<" => "lt",
                    ">" => "gt",
                    "<=" => "le",
                    ">=" => "ge",
                    "&&" => "and",
                    "||" => "or",
                    other => return Err(format!("the operator {other} is not translated")),
                };
                let extra = match name {
                    "eq" | "seq" | "ne" | "sne" => format!(", {flags}"),
                    "and" | "or" => format!(", {left_boxed}"),
                    _ => String::new(),
                };
                (
                    format!("hop_js('{name}', {x}, {y}{extra})"),
                    name == "add" && (xt || yt),
                )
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
                    ("toString", []) => (format!("hop_js('to_string', {s})"), true),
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
                let boxed = args.first().is_some_and(|e| self.boxed(e));
                let js = |op: &str| -> Result<String, String> {
                    match a.as_slice() {
                        [x] if boxed => Ok(format!("hop_js('{op}', hop_empty_to_null({x}))")),
                        [x] => Ok(format!("hop_js('{op}', {x})")),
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
                    "String" => (js("str")?, true),
                    "num2str" => match a.as_slice() {
                        [_] => (js("num2str")?, true),
                        _ => return Err(
                            "num2str with a format is not translated; use to_text or format_date"
                                .into(),
                        ),
                    },
                    "str2num" => (js("str2num")?, false),
                    "Number" => (js("number")?, false),
                    "parseFloat" => (js("parse_float")?, false),
                    "parseInt" => (js("parse_int")?, false),
                    "isNull" => match a.as_slice() {
                        [x] if boxed => (format!("hop_empty_to_null({x}) is null"), false),
                        [x] => (format!("{x} is null"), false),
                        _ => return Err("isNull takes one value".into()),
                    },
                    // Hop's replace() takes a regular expression.
                    "replace" if a.len() == 3 => {
                        if !matches!(args[1], E::Str(_)) {
                            return Err("replace() needs a fixed pattern".into());
                        }
                        (format!("regex_replace({}, {}, {})", a[0], a[1], a[2]), true)
                    }
                    // Java's system properties are variables in Hop and Pentaho.
                    "getVariable"
                        if matches!(args.first(), Some(E::Str(n)) if ["java.", "os.", "user.", "file."]
                            .iter()
                            .any(|p| n.starts_with(p))) =>
                    {
                        return Err("getVariable reads a Java system property; rewrite it".into());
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

    pub(super) fn math(&mut self, m: &str, a: &[String]) -> Result<(String, bool), String> {
        if !matches!(m, "round" | "floor" | "ceil" | "abs") {
            return Err(format!("Math.{m}() is not translated; rewrite it"));
        }
        match a {
            [x] => Ok((format!("hop_js('{m}', {x})"), false)),
            _ => Err(format!("Math.{m}() takes one value")),
        }
    }
}

fn is_comparison(op: &str) -> bool {
    matches!(op, "==" | "!=" | "===" | "!==" | "<" | "<=" | ">" | ">=")
}

pub(super) fn quote(s: &str) -> Result<String, String> {
    if !s.contains('\'') {
        Ok(format!("'{s}'"))
    } else if !s.contains('"') {
        Ok(format!("\"{s}\""))
    } else {
        Ok(format!("'{}'", s.replace('\'', "''")))
    }
}

/// A column name; with backquotes when it is not a plain name.
pub(super) fn column(w: &str) -> String {
    if w.chars().all(|c| c.is_alphanumeric() || c == '_') {
        w.to_string()
    } else {
        format!("`{w}`")
    }
}
