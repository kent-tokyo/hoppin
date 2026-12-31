//! The part of Java that Hop's Java expression (Janino) transform is mostly
//! used for: `hop_java(code, "name:Type", value, ...)`. Anything outside it is
//! refused when the definition is read, and a value Java would throw on stops
//! the row, so a result is never a guess.

use hoppin_core::data::Value;
use regex::Regex;
use unicode_normalization::UnicodeNormalization;

/// The static type of an expression. `Int` is a Java `int` (a literal or a
/// length); `Long` and `Double` are what Hop's Integer and Number fields hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ty {
    Str,
    Int,
    Long,
    Double,
    Bool,
    Null,
}

impl Ty {
    fn number(self) -> bool {
        matches!(self, Ty::Int | Ty::Long | Ty::Double)
    }
}

#[derive(Debug, Clone, PartialEq)]
enum V {
    Str(String),
    Int(i64),
    Long(i64),
    Double(f64),
    Bool(bool),
    Null,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Method {
    Equals,
    Length,
    Trim,
    IsEmpty,
    StartsWith,
    EndsWith,
    Contains,
    Substring,
    Matches,
    Upper,
    Lower,
    Round,
    Abs,
    StripAccents,
    CapitalizeFully,
}

#[derive(Debug, Clone)]
enum Node {
    Lit(V),
    Field(usize),
    Not(Box<Node>),
    Neg(Box<Node>),
    Binary(&'static str, Box<Node>, Box<Node>, Ty),
    Cond(Box<Node>, Box<Node>, Box<Node>, Ty),
    Call(Method, Vec<Node>, Option<Regex>),
}

/// A checked expression.
#[derive(Debug, Clone)]
pub(crate) struct Program {
    root: Node,
    ty: Ty,
}

/// Checks `code` over fields given as (name, Hop type). Returns the names it
/// reads, and the Hop type of its result: `String`, `Integer`, `Number` or
/// `Boolean`.
pub fn check_java_expression(
    code: &str,
    fields: &[(String, String)],
) -> Result<(Vec<String>, &'static str), String> {
    let mut used = Vec::new();
    let names: Vec<&str> = fields.iter().map(|(n, _)| n.as_str()).collect();
    for token in lex(code)? {
        if let Token::Name(n) = token
            && names.contains(&n.as_str())
            && !used.contains(&n)
        {
            used.push(n);
        }
    }
    let types: Vec<(String, String)> = used
        .iter()
        .filter_map(|u| fields.iter().find(|(n, _)| n == u).cloned())
        .collect();
    let program = Program::new(code, &types)?;
    Ok((used, program.result_type()))
}

#[derive(Debug, Clone, PartialEq)]
enum Token {
    Name(String),
    Str(String),
    Int(i64),
    Long(i64),
    Double(f64),
    Op(&'static str),
}

const OPS: [&str; 20] = [
    "==", "!=", "<=", ">=", "&&", "||", "<", ">", "+", "-", "*", "/", "%", "!", "?", ":", "(", ")",
    ".", ",",
];

fn lex(code: &str) -> Result<Vec<Token>, String> {
    let c: Vec<char> = code.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < c.len() {
        let ch = c[i];
        if ch.is_whitespace() {
            i += 1;
        } else if ch.is_alphabetic() || ch == '_' || ch == '$' {
            let start = i;
            while i < c.len() && (c[i].is_alphanumeric() || c[i] == '_' || c[i] == '$') {
                i += 1;
            }
            out.push(Token::Name(c[start..i].iter().collect()));
        } else if ch.is_ascii_digit() {
            let start = i;
            while i < c.len() && (c[i].is_ascii_digit() || c[i] == '.') {
                i += 1;
            }
            let text: String = c[start..i].iter().collect();
            let bad = || format!("the number `{text}` is not supported");
            if i < c.len() && matches!(c[i], 'L' | 'l') {
                out.push(Token::Long(text.parse().map_err(|_| bad())?));
                i += 1;
            } else if i < c.len() && (c[i].is_alphanumeric() || c[i] == '_') {
                return Err(bad());
            } else if text.contains('.') {
                out.push(Token::Double(text.parse().map_err(|_| bad())?));
            } else if text.len() > 1 && text.starts_with('0') {
                return Err(bad());
            } else {
                out.push(Token::Int(text.parse::<i32>().map_err(|_| bad())?.into()));
            }
        } else if ch == '"' {
            let mut text = String::new();
            i += 1;
            loop {
                match c.get(i) {
                    None => return Err("a text is missing its closing quote".into()),
                    Some('"') => break,
                    Some('\\') => {
                        i += 1;
                        text.push(match c.get(i) {
                            Some('n') => '\n',
                            Some('t') => '\t',
                            Some('r') => '\r',
                            Some(&e @ ('\\' | '"' | '\'')) => e,
                            _ => return Err("this escape in a text is not supported".into()),
                        });
                    }
                    Some(&other) => text.push(other),
                }
                i += 1;
            }
            i += 1;
            out.push(Token::Str(text));
        } else {
            let rest: String = c[i..c.len().min(i + 2)].iter().collect();
            let op = OPS
                .iter()
                .find(|o| rest.starts_with(**o))
                .ok_or_else(|| format!("`{ch}` is not supported"))?;
            out.push(Token::Op(op));
            i += op.len();
        }
    }
    Ok(out)
}

struct Parser<'a> {
    tokens: Vec<Token>,
    at: usize,
    fields: &'a [(String, String)],
    depth: usize,
}

impl Parser<'_> {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.at)
    }

    fn take(&mut self, op: &str) -> bool {
        let found = matches!(self.peek(), Some(Token::Op(o)) if *o == op);
        self.at += usize::from(found);
        found
    }

    fn expect(&mut self, op: &str) -> Result<(), String> {
        if self.take(op) {
            Ok(())
        } else {
            Err(format!("`{op}` is expected"))
        }
    }

    fn expression(&mut self) -> Result<(Node, Ty), String> {
        self.depth += 1;
        if self.depth > 100 {
            return Err("the expression is nested too deeply".into());
        }
        let (test, ty) = self.binary(0)?;
        let out = if self.take("?") {
            if ty != Ty::Bool {
                return Err("the condition before `?` is not a boolean".into());
            }
            let (yes, a) = self.expression()?;
            self.expect(":")?;
            let (no, b) = self.expression()?;
            let ty = match (a, b) {
                (a, b) if a == b => a,
                (Ty::Null, Ty::Int) | (Ty::Int, Ty::Null) => Ty::Int,
                (Ty::Null, t) | (t, Ty::Null) => t,
                (a, b) if a.number() && b.number() => wider(a, b),
                _ => return Err("the two sides of `?:` have different types".into()),
            };
            (
                Node::Cond(Box::new(test), Box::new(yes), Box::new(no), ty),
                ty,
            )
        } else {
            (test, ty)
        };
        self.depth -= 1;
        Ok(out)
    }

    fn binary(&mut self, level: usize) -> Result<(Node, Ty), String> {
        const LEVELS: [&[&str]; 6] = [
            &["||"],
            &["&&"],
            &["==", "!="],
            &["<", "<=", ">", ">="],
            &["+", "-"],
            &["*", "/", "%"],
        ];
        let Some(ops) = LEVELS.get(level) else {
            return self.unary();
        };
        let (mut left, mut a) = self.binary(level + 1)?;
        while let Some(Token::Op(op)) = self.peek()
            && ops.contains(op)
        {
            let op = *op;
            self.at += 1;
            let (right, b) = self.binary(level + 1)?;
            let ty = self.result(op, &left, a, &right, b)?;
            left = Node::Binary(op, Box::new(left), Box::new(right), ty);
            a = ty;
        }
        Ok((left, a))
    }

    fn result(&self, op: &str, left: &Node, a: Ty, right: &Node, b: Ty) -> Result<Ty, String> {
        let wrong = || Err(format!("`{op}` is not supported between these types"));
        match op {
            "||" | "&&" if a == Ty::Bool && b == Ty::Bool => Ok(Ty::Bool),
            "==" | "!=" => {
                // Java compares two objects by reference, not by value.
                let boxed = |n: &Node| matches!(n, Node::Field(_));
                if a == Ty::Null || b == Ty::Null {
                    Ok(Ty::Bool)
                } else if a == Ty::Str || b == Ty::Str {
                    Err(format!("`{op}` compares texts by reference in Java"))
                } else if boxed(left) && boxed(right) {
                    Err(format!("`{op}` compares two fields by reference in Java"))
                } else if (a.number() && b.number()) || (a == Ty::Bool && b == Ty::Bool) {
                    Ok(Ty::Bool)
                } else {
                    wrong()
                }
            }
            "<" | "<=" | ">" | ">=" if a.number() && b.number() => Ok(Ty::Bool),
            "+" if a == Ty::Str || b == Ty::Str => Ok(Ty::Str),
            "+" | "-" | "*" | "/" | "%" if a.number() && b.number() => Ok(wider(a, b)),
            _ => wrong(),
        }
    }

    fn unary(&mut self) -> Result<(Node, Ty), String> {
        if self.take("!") {
            let (n, ty) = self.unary()?;
            if ty != Ty::Bool {
                return Err("`!` needs a boolean".into());
            }
            return Ok((Node::Not(Box::new(n)), ty));
        }
        if self.take("-") {
            let (n, ty) = self.unary()?;
            if !ty.number() {
                return Err("`-` needs a number".into());
            }
            return Ok((Node::Neg(Box::new(n)), ty));
        }
        let (mut node, mut ty) = self.primary()?;
        while self.take(".") {
            let Some(Token::Name(method)) = self.peek().cloned() else {
                return Err("a method name is expected after `.`".into());
            };
            self.at += 1;
            let args = self.arguments()?;
            (node, ty) = method_call(node, ty, &method, args)?;
        }
        Ok((node, ty))
    }

    fn arguments(&mut self) -> Result<Vec<(Node, Ty)>, String> {
        self.expect("(")?;
        if self.take(")") {
            return Ok(Vec::new());
        }
        let mut args = vec![self.expression()?];
        while self.take(",") {
            args.push(self.expression()?);
        }
        self.expect(")")?;
        Ok(args)
    }

    fn primary(&mut self) -> Result<(Node, Ty), String> {
        if self.take("(") {
            let inner = self.expression()?;
            self.expect(")")?;
            return Ok(inner);
        }
        let token = self
            .peek()
            .cloned()
            .ok_or("the expression ends too early")?;
        self.at += 1;
        let lit = |v: V, t: Ty| Ok((Node::Lit(v), t));
        match token {
            Token::Str(s) => lit(V::Str(s), Ty::Str),
            Token::Int(i) => lit(V::Int(i), Ty::Int),
            Token::Long(i) => lit(V::Long(i), Ty::Long),
            Token::Double(d) => lit(V::Double(d), Ty::Double),
            Token::Name(n) => match n.as_str() {
                "null" => lit(V::Null, Ty::Null),
                "true" => lit(V::Bool(true), Ty::Bool),
                "false" => lit(V::Bool(false), Ty::Bool),
                _ => {
                    if let Some(i) = self.fields.iter().position(|(f, _)| *f == n) {
                        let ty = match self.fields[i].1.as_str() {
                            "String" => Ty::Str,
                            "Integer" => Ty::Long,
                            "Number" => Ty::Double,
                            "Boolean" => Ty::Bool,
                            other => {
                                return Err(format!("the {other} field `{n}` is not supported"));
                            }
                        };
                        Ok((Node::Field(i), ty))
                    } else {
                        self.static_call(n)
                    }
                }
            },
            Token::Op(o) => Err(format!("`{o}` is not expected here")),
        }
    }

    fn static_call(&mut self, first: String) -> Result<(Node, Ty), String> {
        let mut path = first;
        while self.take(".") {
            let Some(Token::Name(n)) = self.peek() else {
                break;
            };
            path = format!("{path}.{n}");
            self.at += 1;
        }
        let method = match path.as_str() {
            "Math.round" | "java.lang.Math.round" => Method::Round,
            "Math.abs" | "java.lang.Math.abs" => Method::Abs,
            "org.apache.commons.lang3.StringUtils.stripAccents" => Method::StripAccents,
            "org.apache.commons.text.WordUtils.capitalizeFully"
            | "org.apache.commons.lang.WordUtils.capitalizeFully" => Method::CapitalizeFully,
            _ => return Err(format!("`{path}` is not a known field or method")),
        };
        let args = self.arguments()?;
        let Ok([(arg, ty)]) = <[_; 1]>::try_from(args) else {
            return Err(format!("`{path}` takes one argument"));
        };
        let out = match (method, ty) {
            (Method::Round, Ty::Double) => Ty::Long,
            (Method::Abs, t) if t.number() => t,
            (Method::StripAccents | Method::CapitalizeFully, Ty::Str) => Ty::Str,
            _ => return Err(format!("`{path}` is not supported for this type")),
        };
        Ok((Node::Call(method, vec![arg], None), out))
    }
}

fn method_call(
    target: Node,
    ty: Ty,
    name: &str,
    args: Vec<(Node, Ty)>,
) -> Result<(Node, Ty), String> {
    if ty != Ty::Str {
        return Err(format!("`.{name}()` is supported on texts only"));
    }
    let types: Vec<Ty> = args.iter().map(|a| a.1).collect();
    let (method, out) = match (name, types.as_slice()) {
        ("equals", [Ty::Str]) => (Method::Equals, Ty::Bool),
        ("length", []) => (Method::Length, Ty::Int),
        ("trim", []) => (Method::Trim, Ty::Str),
        ("isEmpty", []) => (Method::IsEmpty, Ty::Bool),
        ("startsWith", [Ty::Str]) => (Method::StartsWith, Ty::Bool),
        ("endsWith", [Ty::Str]) => (Method::EndsWith, Ty::Bool),
        ("contains", [Ty::Str]) => (Method::Contains, Ty::Bool),
        ("substring", [Ty::Int] | [Ty::Int, Ty::Int]) => (Method::Substring, Ty::Str),
        ("matches", [Ty::Str]) => (Method::Matches, Ty::Bool),
        ("toUpperCase", []) => (Method::Upper, Ty::Str),
        ("toLowerCase", []) => (Method::Lower, Ty::Str),
        _ => return Err(format!("`.{name}()` is not supported")),
    };
    let regex = match (method, args.first()) {
        (Method::Matches, Some((Node::Lit(V::Str(p)), _))) => Some(java_regex(p)?),
        (Method::Matches, _) => return Err("`.matches()` needs a literal pattern".into()),
        _ => None,
    };
    let mut nodes = vec![target];
    nodes.extend(args.into_iter().map(|a| a.0));
    Ok((Node::Call(method, nodes, regex), out))
}

/// A Java pattern that must match the whole text. Java's `\d`, `\w`, `\s` and
/// `\b` are ASCII.
fn java_regex(pattern: &str) -> Result<Regex, String> {
    let mut out = String::from(r"\A(?:");
    let mut chars = pattern.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\\' {
            // Class unions and intersections mean other things here.
            if c == '&' && chars.peek() == Some(&'&') {
                return Err("`&&` in a pattern is not supported".into());
            }
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('d') => out.push_str("[0-9]"),
            Some('D') => out.push_str("[^0-9]"),
            Some('w') => out.push_str("[A-Za-z0-9_]"),
            Some('W') => out.push_str("[^A-Za-z0-9_]"),
            Some('s') => out.push_str(r"[ \t\n\x0B\x0C\r]"),
            Some('S') => out.push_str(r"[^ \t\n\x0B\x0C\r]"),
            Some('b') => out.push_str(r"(?-u:\b)"),
            Some(e) if !e.is_ascii_alphanumeric() => {
                out.push('\\');
                out.push(e);
            }
            _ => return Err(format!("the pattern `{pattern}` is not supported")),
        }
    }
    out.push_str(r")\z");
    Regex::new(&out).map_err(|_| format!("the pattern `{pattern}` is not supported"))
}

fn wider(a: Ty, b: Ty) -> Ty {
    if a == Ty::Double || b == Ty::Double {
        Ty::Double
    } else if a == Ty::Long || b == Ty::Long {
        Ty::Long
    } else {
        Ty::Int
    }
}

/// A double as Java's `Double.toString` writes it.
fn double_text(d: f64) -> String {
    if d == 0.0 || (1e-3..1e7).contains(&d.abs()) || !d.is_finite() {
        return format!("{d:?}");
    }
    let text = format!("{d:e}");
    let (mantissa, exponent) = text.split_once('e').unwrap_or((&text, "0"));
    let point = if mantissa.contains('.') { "" } else { ".0" };
    format!("{mantissa}{point}E{exponent}")
}

fn null() -> String {
    "a value is null where Java would throw a NullPointerException".into()
}

fn double(v: &V) -> Result<f64, String> {
    match v {
        V::Int(i) | V::Long(i) => Ok(*i as f64),
        V::Double(d) => Ok(*d),
        V::Null => Err(null()),
        _ => Err("not a number".into()),
    }
}

fn boolean(v: &V) -> Result<bool, String> {
    match v {
        V::Bool(b) => Ok(*b),
        _ => Err(null()),
    }
}

fn number(ty: Ty, v: V) -> Result<V, String> {
    Ok(match (ty, v) {
        (_, V::Null) => V::Null,
        (Ty::Double, v) => V::Double(double(&v)?),
        (Ty::Long, V::Int(i)) => V::Long(i),
        (_, v) => v,
    })
}

impl Program {
    /// `fields` are the (name, Hop type) pairs whose values `run` gets.
    pub(crate) fn new(code: &str, fields: &[(String, String)]) -> Result<Program, String> {
        let mut p = Parser {
            tokens: lex(code)?,
            at: 0,
            fields,
            depth: 0,
        };
        let (root, ty) = p.expression()?;
        if p.at < p.tokens.len() {
            return Err("this is more than one supported expression".into());
        }
        if ty == Ty::Null {
            return Err("the expression is always null".into());
        }
        Ok(Program { root, ty })
    }

    pub(crate) fn result_type(&self) -> &'static str {
        match self.ty {
            Ty::Str => "String",
            Ty::Int | Ty::Long => "Integer",
            Ty::Double => "Number",
            Ty::Bool | Ty::Null => "Boolean",
        }
    }

    /// Runs the expression; `values` follow the fields' order.
    pub(crate) fn run(
        &self,
        fields: &[(String, String)],
        values: &[Value],
    ) -> Result<Value, String> {
        let mut row = Vec::with_capacity(values.len());
        for ((name, ty), value) in fields.iter().zip(values) {
            let text = value.to_string();
            let bad = || format!("`{text}` in `{name}` is not {ty}");
            row.push(match (ty.as_str(), value) {
                (_, Value::Null) => V::Null,
                (_, Value::Text(t)) if t.is_empty() => V::Null,
                ("String", _) => V::Str(text),
                ("Integer", _) => V::Long(text.parse().map_err(|_| bad())?),
                ("Number", _) => V::Double(text.parse().map_err(|_| bad())?),
                (_, Value::Bool(b)) => V::Bool(*b),
                _ => return Err(bad()),
            });
        }
        Ok(match eval(&self.root, &row)? {
            V::Str(s) => Value::Text(s),
            V::Int(i) | V::Long(i) => Value::Int(i),
            V::Double(d) if d.is_finite() => Value::Float(d),
            V::Double(_) => return Err("the result is not a finite number".into()),
            V::Bool(b) => Value::Bool(b),
            V::Null => Value::Null,
        })
    }
}

fn eval(node: &Node, row: &[V]) -> Result<V, String> {
    Ok(match node {
        Node::Lit(v) => v.clone(),
        Node::Field(i) => row[*i].clone(),
        Node::Not(n) => V::Bool(!boolean(&eval(n, row)?)?),
        Node::Neg(n) => match eval(n, row)? {
            V::Int(i) => V::Int(-i),
            V::Long(i) => V::Long(i.checked_neg().ok_or("number overflow")?),
            v => V::Double(-double(&v)?),
        },
        Node::Cond(test, yes, no, ty) => {
            let side = if boolean(&eval(test, row)?)? { yes } else { no };
            let v = eval(side, row)?;
            if ty.number() { number(*ty, v)? } else { v }
        }
        Node::Binary(op, a, b, ty) => binary(op, a, b, *ty, row)?,
        Node::Call(method, args, regex) => call(*method, args, regex.as_ref(), row)?,
    })
}

fn binary(op: &str, a: &Node, b: &Node, ty: Ty, row: &[V]) -> Result<V, String> {
    let a = eval(a, row)?;
    if op == "&&" || op == "||" {
        let first = boolean(&a)?;
        return Ok(V::Bool(if first == (op == "||") {
            first
        } else {
            boolean(&eval(b, row)?)?
        }));
    }
    let b = eval(b, row)?;
    if op == "==" || op == "!=" {
        let same = match (&a, &b) {
            (V::Null, V::Null) => true,
            (V::Null, other) | (other, V::Null) => {
                // Unboxing a null to compare it with a primitive throws.
                if matches!(other, V::Int(_)) {
                    return Err(null());
                }
                false
            }
            (V::Bool(x), V::Bool(y)) => x == y,
            (V::Int(x) | V::Long(x), V::Int(y) | V::Long(y)) => x == y,
            (V::Str(_), _) | (_, V::Str(_)) => false,
            _ => double(&a)? == double(&b)?,
        };
        return Ok(V::Bool(same == (op == "==")));
    }
    if ty == Ty::Str {
        let text = |v: V| match v {
            V::Str(s) => s,
            V::Int(i) | V::Long(i) => i.to_string(),
            V::Double(d) => double_text(d),
            V::Bool(x) => x.to_string(),
            V::Null => "null".to_string(),
        };
        return Ok(V::Str(text(a) + &text(b)));
    }
    if ty == Ty::Bool {
        let (x, y) = match (&a, &b) {
            (V::Int(x) | V::Long(x), V::Int(y) | V::Long(y)) => (x.cmp(y) as i8, 0),
            _ => {
                let (x, y) = (double(&a)?, double(&b)?);
                (x.partial_cmp(&y).ok_or("not a number")? as i8, 0)
            }
        };
        return Ok(V::Bool(match op {
            "<" => x < y,
            "<=" => x <= y,
            ">" => x > y,
            _ => x >= y,
        }));
    }
    if ty == Ty::Double {
        let (x, y) = (double(&a)?, double(&b)?);
        return Ok(V::Double(match op {
            "+" => x + y,
            "-" => x - y,
            "*" => x * y,
            "/" => x / y,
            _ => x % y,
        }));
    }
    let (V::Int(x) | V::Long(x), V::Int(y) | V::Long(y)) = (&a, &b) else {
        return Err(null());
    };
    let n = match op {
        "+" => x.checked_add(*y),
        "-" => x.checked_sub(*y),
        "*" => x.checked_mul(*y),
        "/" => x.checked_div(*y),
        _ => x.checked_rem(*y),
    }
    .ok_or("division by zero or number overflow")?;
    if ty == Ty::Int {
        // Java would wrap around; stop instead.
        i32::try_from(n).map_err(|_| "number overflow")?;
        Ok(V::Int(n))
    } else {
        Ok(V::Long(n))
    }
}

fn call(method: Method, args: &[Node], regex: Option<&Regex>, row: &[V]) -> Result<V, String> {
    let first = eval(&args[0], row)?;
    let second = args.get(1).map(|a| eval(a, row)).transpose()?;
    let third = args.get(2).map(|a| eval(a, row)).transpose()?;
    match method {
        Method::Round => {
            return Ok(V::Long((double(&first)? + 0.5).floor() as i64));
        }
        Method::Abs => {
            return Ok(match first {
                V::Int(i) => V::Int(i.abs()),
                V::Long(i) => V::Long(i.checked_abs().ok_or("number overflow")?),
                v => V::Double(double(&v)?.abs()),
            });
        }
        // Both return null for null.
        Method::StripAccents | Method::CapitalizeFully if first == V::Null => return Ok(V::Null),
        _ => {}
    }
    let V::Str(s) = first else {
        return Err(null());
    };
    let other = match &second {
        Some(V::Str(o)) => o.as_str(),
        _ => "",
    };
    if matches!(
        method,
        Method::StartsWith | Method::EndsWith | Method::Contains | Method::Matches
    ) && second == Some(V::Null)
    {
        return Err(null());
    }
    Ok(match method {
        Method::Equals => V::Bool(second == Some(V::Str(s))),
        Method::Length => V::Int(s.encode_utf16().count() as i64),
        Method::Trim => V::Str(s.trim_matches(|c| c <= ' ').to_string()),
        Method::IsEmpty => V::Bool(s.is_empty()),
        Method::StartsWith => V::Bool(s.starts_with(other)),
        Method::EndsWith => V::Bool(s.ends_with(other)),
        Method::Contains => V::Bool(s.contains(other)),
        Method::Matches => V::Bool(regex.is_some_and(|r| r.is_match(&s))),
        Method::Upper => V::Str(s.to_uppercase()),
        Method::Lower => V::Str(s.to_lowercase()),
        Method::Substring => {
            let units: Vec<u16> = s.encode_utf16().collect();
            let from = match second {
                Some(V::Int(i)) => usize::try_from(i).ok(),
                _ => None,
            };
            let to = match third {
                Some(V::Int(i)) => usize::try_from(i).ok(),
                _ => Some(units.len()),
            };
            let rest = from
                .zip(to)
                .and_then(|(i, j)| units.get(i..j))
                .ok_or("substring is outside the text")?;
            V::Str(String::from_utf16(rest).map_err(|_| "substring splits a character")?)
        }
        Method::StripAccents => V::Str(
            s.nfd()
                .filter(|c| !('\u{300}'..='\u{36f}').contains(c))
                .map(|c| match c {
                    'Ł' => 'L',
                    'ł' => 'l',
                    c => c,
                })
                .nfc()
                .collect(),
        ),
        Method::CapitalizeFully => {
            let mut start = true;
            V::Str(
                s.to_lowercase()
                    .chars()
                    .map(|c| {
                        let first = start;
                        start =
                            c.is_whitespace() && !matches!(c, '\u{a0}' | '\u{2007}' | '\u{202f}');
                        let mut upper = c.to_uppercase();
                        match (first, upper.next(), upper.next()) {
                            (true, Some(u), None) => u,
                            _ => c,
                        }
                    })
                    .collect(),
            )
        }
        Method::Round | Method::Abs => return Err("unreachable".into()),
    })
}

#[cfg(test)]
#[path = "../../tests/unit/java_tests.rs"]
mod tests;
