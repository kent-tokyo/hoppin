//! Expressions: conditions for filters (`金額 >= 0 and 区分 in ("A", "B")`)
//! and values for `calc` steps (`round(金額 * 1.1)`, `trim(姓) || ' ' || 名`).
//!
//! Grammar (keywords and function names in any case):
//!
//! ```text
//! expr    = and ("or" and)*
//! and     = not ("and" not)*
//! not     = "not" not | test
//! test    = concat ( op concat
//!                  | "is" ["not"] "null"
//!                  | ["not"] "in" "(" expr ("," expr)* ")"
//!                  | ["not"] ("contains" | "starts with" | "ends with") concat )?
//! op      = "=" | "==" | "!=" | "<>" | "<" | "<=" | ">" | ">="
//! concat  = sum ("||" sum)*
//! sum     = product (("+" | "-") product)*
//! product = unary (("*" | "/" | "%") unary)*
//! unary   = "-" unary | primary
//! primary = column | `column with spaces` | "text" | 'text' | number
//!         | true | false | null | "(" expr ")" | function "(" [expr ("," expr)*] ")"
//!         | "case" ("when" expr "then" expr)+ ["else" expr] "end"
//! ```
//!
//! Operators need spaces around them when they sit between names:
//! `数量/箱` is one column name, `数量 / 箱` divides.
//!
//! Numbers are exact decimals (business formats such as `1,234` or `▲500`
//! in text columns count as numbers); comparisons with other values are by
//! text, dates in ISO order. A comparison with NULL is false; arithmetic
//! with NULL is NULL. A value that cannot be used (text where a number or
//! date is needed, division by zero) is an error for that row, so the row
//! is rejected and reported rather than silently changed.

use std::borrow::Cow;
use std::cmp::Ordering;
use std::fmt::Write as _;

use hoppin_core::data::{DataType, Field, Schema, Value};
use hoppin_core::date::{Timestamp, parse_date, parse_timestamp};
use hoppin_core::number::{parse_leading_point, parse_number, parse_number_cow};
use rust_decimal::Decimal;

use crate::wide::{self, Wide};

use crate::funcs::{self, Func};

/// A parsed expression. Columns are names until [`Expr::resolve`].
#[derive(Debug, Clone)]
pub enum Expr {
    Lit(Value),
    Col(String),
    /// A resolved column: index, name, type.
    Idx(usize, String, DataType),
    Neg(Box<Expr>),
    Arith(Box<Expr>, Arith, Box<Expr>),
    Concat(Vec<Expr>),
    Compare(Box<Expr>, Op, Box<Expr>),
    IsNull(Box<Expr>, bool),
    In(Box<Expr>, Vec<Expr>, bool),
    Text(Box<Expr>, TextOp, Box<Expr>, bool),
    And(Vec<Expr>),
    Or(Vec<Expr>),
    Not(Box<Expr>),
    Call(Box<Func>, Vec<Expr>),
    Case(Vec<(Expr, Expr)>, Option<Box<Expr>>),
    /// Values computed once and then read by name in the body: the arguments
    /// of a function that use one twice (`random()` must not give two
    /// numbers). The `usize` is the width of the row they are added to.
    Bind(usize, Vec<(String, Expr)>, Box<Expr>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Arith {
    Add,
    Sub,
    Mul,
    Div,
    Rem,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextOp {
    Contains,
    StartsWith,
    EndsWith,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Tok {
    Word(String),
    Quoted(String),
    Str(String),
    Num(String),
    Sym(&'static str),
}

/// Characters that end a name.
const BREAK: &str = "=<>!(),\"'`";
/// Operators; inside a name they are part of it (`数量/箱`).
const OPERATORS: &str = "+-*/%|";

/// Whether an operator is part of the name (`数量/箱`).
pub(crate) fn has_operator(name: &str) -> bool {
    name.contains(|c| OPERATORS.contains(c))
}

/// Words that are never a column or a function.
pub(crate) fn reserved(word: &str) -> bool {
    let w = word.to_ascii_lowercase();
    KEYWORDS.contains(&w.as_str()) || matches!(w.as_str(), "true" | "false" | "null" | "case")
}

pub(crate) fn tokenize(s: &str) -> Result<Vec<Tok>, String> {
    Ok(tokenize_at(s)?.into_iter().map(|(t, _)| t).collect())
}

/// The tokens and where each one is in the text.
pub(crate) fn tokenize_at(s: &str) -> Result<Vec<(Tok, std::ops::Range<usize>)>, String> {
    let mut out = Vec::new();
    let mut it = s.char_indices().peekable();
    while let Some(&(i, c)) = it.peek() {
        if c.is_whitespace() {
            it.next();
            continue;
        }
        let two = s.get(i..i + 2).unwrap_or("");
        if let Some(sym) = ["<=", ">=", "<>", "!=", "==", "||"]
            .into_iter()
            .find(|t| *t == two)
        {
            out.push((Tok::Sym(sym), i..i + 2));
            it.next();
            it.next();
            continue;
        }
        if let Some(sym) = ["=", "<", ">", "(", ")", ",", "+", "-", "*", "/", "%"]
            .into_iter()
            .find(|t| t.starts_with(c))
        {
            out.push((Tok::Sym(sym), i..i + 1));
            it.next();
            continue;
        }
        if matches!(c, '"' | '\'' | '`') {
            it.next();
            let mut text = String::new();
            let mut closed = false;
            while let Some((_, d)) = it.next() {
                if d == c {
                    if it.peek().map(|p| p.1) == Some(c) {
                        text.push(c);
                        it.next();
                        continue;
                    }
                    closed = true;
                    break;
                }
                text.push(d);
            }
            if !closed {
                return Err(format!("{c}{text} is missing its closing {c}"));
            }
            let end = it.peek().map_or(s.len(), |p| p.0);
            let tok = if c == '`' {
                Tok::Quoted(text)
            } else {
                Tok::Str(text)
            };
            out.push((tok, i..end));
            continue;
        }
        let mut word = String::new();
        while let Some(&(_, d)) = it.peek() {
            if d.is_whitespace() || BREAK.contains(d) {
                break;
            }
            word.push(d);
            it.next();
        }
        if word.is_empty() {
            return Err(format!("unexpected `{c}`"));
        }
        let numeric = word.chars().all(|d| d.is_ascii_digit() || d == '.')
            && word.chars().any(|d| d.is_ascii_digit());
        let at = i..i + word.len();
        out.push((
            if numeric {
                Tok::Num(word)
            } else {
                Tok::Word(word)
            },
            at,
        ));
    }
    Ok(out)
}

/// Function names of the values that change from call to call.
pub(crate) const VOLATILE: &[&str] = &[
    "random",
    "rand",
    "random_int",
    "random_text",
    "uuid",
    "uuid4",
    "fake",
    "now",
    "current_timestamp",
    "today",
    "current_date",
    "zoned_time",
];

/// See [`Expr::Bind`].
pub(crate) const BIND: &str = "hop__bind";

/// Whether an expression text calls one of [`VOLATILE`].
pub(crate) fn is_volatile(text: &str) -> bool {
    tokenize(text).is_ok_and(|t| {
        t.windows(2).any(|w| {
            matches!(w, [Tok::Word(n), Tok::Sym("(")]
                if VOLATILE.iter().any(|v| v.eq_ignore_ascii_case(n)))
        })
    })
}

const KEYWORDS: &[&str] = &[
    "and", "or", "not", "is", "in", "contains", "starts", "ends", "with", "when", "then", "else",
    "end",
];

struct Parser {
    toks: Vec<Tok>,
    pos: usize,
    /// How deeply parentheses, `not`, `-` and `case` are nested here.
    depth: usize,
    /// `+ - * / %` seen: each makes the tree one level deeper.
    ops: usize,
}

/// Deeper expressions are refused: reading and evaluating them recurses, and
/// a stack overflow would end the whole process.
const MAX_DEPTH: usize = 200;
const MAX_OPS: usize = 500;

impl Parser {
    fn peek_kw(&self, kw: &str) -> bool {
        matches!(self.toks.get(self.pos), Some(Tok::Word(w)) if w.eq_ignore_ascii_case(kw))
    }

    fn eat_kw(&mut self, kw: &str) -> bool {
        let yes = self.peek_kw(kw);
        if yes {
            self.pos += 1;
        }
        yes
    }

    fn peek_sym(&self, sym: &str) -> bool {
        matches!(self.toks.get(self.pos), Some(Tok::Sym(s)) if *s == sym)
    }

    fn eat_sym(&mut self, sym: &str) -> bool {
        let yes = self.peek_sym(sym);
        if yes {
            self.pos += 1;
        }
        yes
    }

    fn deeper(&mut self) -> Result<(), String> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err("the expression is nested too deeply".into());
        }
        Ok(())
    }

    fn operator(&mut self) -> Result<(), String> {
        self.ops += 1;
        if self.ops > MAX_OPS {
            return Err(format!(
                "the expression has more than {MAX_OPS} arithmetic operators; split it into several steps"
            ));
        }
        Ok(())
    }

    fn near(&self) -> String {
        match self.toks.get(self.pos) {
            None => "the end".into(),
            Some(Tok::Word(w) | Tok::Num(w)) => format!("`{w}`"),
            Some(Tok::Quoted(w)) => format!("`{w}`"),
            Some(Tok::Str(w)) => format!("\"{w}\""),
            Some(Tok::Sym(s)) => format!("`{s}`"),
        }
    }

    fn or(&mut self) -> Result<Expr, String> {
        let mut parts = vec![self.and()?];
        while self.eat_kw("or") {
            parts.push(self.and()?);
        }
        Ok(if parts.len() == 1 {
            parts.pop().unwrap()
        } else {
            Expr::Or(parts)
        })
    }

    fn and(&mut self) -> Result<Expr, String> {
        let mut parts = vec![self.not()?];
        while self.eat_kw("and") {
            parts.push(self.not()?);
        }
        Ok(if parts.len() == 1 {
            parts.pop().unwrap()
        } else {
            Expr::And(parts)
        })
    }

    fn not(&mut self) -> Result<Expr, String> {
        self.deeper()?;
        let e = if self.eat_kw("not") {
            Expr::Not(Box::new(self.not()?))
        } else {
            self.test()?
        };
        self.depth -= 1;
        Ok(e)
    }

    fn test(&mut self) -> Result<Expr, String> {
        let left = self.concat()?;
        for (sym, op) in [
            ("=", Op::Eq),
            ("==", Op::Eq),
            ("!=", Op::Ne),
            ("<>", Op::Ne),
            ("<=", Op::Le),
            (">=", Op::Ge),
            ("<", Op::Lt),
            (">", Op::Gt),
        ] {
            if self.eat_sym(sym) {
                let right = self.concat()?;
                if matches!(left, Expr::Lit(Value::Null)) || matches!(right, Expr::Lit(Value::Null))
                {
                    return Err("compare with null using `is null` or `is not null`".into());
                }
                return Ok(Expr::Compare(Box::new(left), op, Box::new(right)));
            }
        }
        if self.eat_kw("is") {
            let negated = self.eat_kw("not");
            if !self.eat_kw("null") {
                return Err(format!(
                    "expected `null` after `is` but found {}",
                    self.near()
                ));
            }
            return Ok(Expr::IsNull(Box::new(left), negated));
        }
        let negated = self.eat_kw("not");
        if self.eat_kw("in") {
            if !self.eat_sym("(") {
                return Err(format!("expected `(` after `in` but found {}", self.near()));
            }
            let mut list = vec![self.or()?];
            while self.eat_sym(",") {
                list.push(self.or()?);
            }
            if !self.eat_sym(")") {
                return Err(format!(
                    "expected `,` or `)` in the list but found {}",
                    self.near()
                ));
            }
            return Ok(Expr::In(Box::new(left), list, negated));
        }
        let text_op = if self.eat_kw("contains") {
            Some(TextOp::Contains)
        } else if self.peek_kw("starts") || self.peek_kw("ends") {
            let starts = self.eat_kw("starts");
            if !starts {
                self.eat_kw("ends");
            }
            if !self.eat_kw("with") {
                return Err(format!("expected `with` but found {}", self.near()));
            }
            Some(if starts {
                TextOp::StartsWith
            } else {
                TextOp::EndsWith
            })
        } else {
            None
        };
        if let Some(op) = text_op {
            return Ok(Expr::Text(
                Box::new(left),
                op,
                Box::new(self.concat()?),
                negated,
            ));
        }
        if negated {
            return Err(format!(
                "expected `in`, `contains`, `starts with` or `ends with` after `not` but found {}",
                self.near()
            ));
        }
        Ok(left)
    }

    fn concat(&mut self) -> Result<Expr, String> {
        let mut parts = vec![self.sum()?];
        while self.eat_sym("||") {
            parts.push(self.sum()?);
        }
        Ok(if parts.len() == 1 {
            parts.pop().unwrap()
        } else {
            Expr::Concat(parts)
        })
    }

    fn sum(&mut self) -> Result<Expr, String> {
        let mut e = self.product()?;
        loop {
            let op = if self.eat_sym("+") {
                Arith::Add
            } else if self.eat_sym("-") {
                Arith::Sub
            } else {
                return Ok(e);
            };
            self.operator()?;
            e = Expr::Arith(Box::new(e), op, Box::new(self.product()?));
        }
    }

    fn product(&mut self) -> Result<Expr, String> {
        let mut e = self.unary()?;
        loop {
            let op = if self.eat_sym("*") {
                Arith::Mul
            } else if self.eat_sym("/") {
                Arith::Div
            } else if self.eat_sym("%") {
                Arith::Rem
            } else {
                return Ok(e);
            };
            self.operator()?;
            e = Expr::Arith(Box::new(e), op, Box::new(self.unary()?));
        }
    }

    fn unary(&mut self) -> Result<Expr, String> {
        self.deeper()?;
        let e = self.signed();
        self.depth -= 1;
        e
    }

    fn signed(&mut self) -> Result<Expr, String> {
        if self.eat_sym("-") {
            return Ok(match self.unary()? {
                Expr::Lit(Value::Int(i)) => Expr::Lit(Value::Int(-i)),
                Expr::Lit(Value::Decimal(d)) if !d.starts_with('-') => {
                    Expr::Lit(Value::Decimal(format!("-{d}")))
                }
                e => Expr::Neg(Box::new(e)),
            });
        }
        if self.eat_sym("+") {
            return self.unary();
        }
        self.primary()
    }

    fn primary(&mut self) -> Result<Expr, String> {
        let t = self
            .toks
            .get(self.pos)
            .cloned()
            .ok_or("a column or value is missing at the end")?;
        self.pos += 1;
        Ok(match t {
            Tok::Word(w) => {
                let lower = w.to_ascii_lowercase();
                match lower.as_str() {
                    "true" => Expr::Lit(Value::Bool(true)),
                    "false" => Expr::Lit(Value::Bool(false)),
                    "null" => Expr::Lit(Value::Null),
                    "case" => self.case()?,
                    BIND if self.peek_sym("(") => self.bind()?,
                    _ if self.peek_sym("(") => {
                        self.pos += 1;
                        let mut args = Vec::new();
                        if !self.eat_sym(")") {
                            args.push(self.or()?);
                            while self.eat_sym(",") {
                                args.push(self.or()?);
                            }
                            if !self.eat_sym(")") {
                                return Err(format!(
                                    "{w}(): expected `,` or `)` but found {}",
                                    self.near()
                                ));
                            }
                        }
                        let f = Func::new(&w, &args)?;
                        Expr::Call(Box::new(f), args)
                    }
                    _ if KEYWORDS.contains(&lower.as_str()) => {
                        self.pos -= 1;
                        return Err(format!("expected a column or value but found `{w}`"));
                    }
                    _ => Expr::Col(w),
                }
            }
            Tok::Quoted(w) => Expr::Col(w),
            Tok::Str(s) => Expr::Lit(Value::Text(s)),
            Tok::Num(n) => Expr::Lit(literal_number(&n)?),
            Tok::Sym("(") => {
                let e = self.or()?;
                if !self.eat_sym(")") {
                    return Err(format!("expected `)` but found {}", self.near()));
                }
                e
            }
            Tok::Sym(s) => {
                self.pos -= 1;
                return Err(format!("expected a column or value but found `{s}`"));
            }
        })
    }

    /// `hop__bind(name, value, ..., body)`, written by functions of the
    /// pipeline's own.
    fn bind(&mut self) -> Result<Expr, String> {
        self.pos += 1;
        let mut parts = vec![self.or()?];
        while self.eat_sym(",") {
            parts.push(self.or()?);
        }
        if !self.eat_sym(")") || parts.len() < 3 || parts.len() % 2 == 0 {
            return Err(format!("{BIND}() is used by the engine only"));
        }
        let body = parts.pop().expect("at least three");
        let mut args = Vec::new();
        let mut parts = parts.into_iter();
        while let (Some(Expr::Col(name)), Some(value)) = (parts.next(), parts.next()) {
            args.push((name, value));
        }
        Ok(Expr::Bind(0, args, Box::new(body)))
    }

    fn case(&mut self) -> Result<Expr, String> {
        let mut arms = Vec::new();
        while self.eat_kw("when") {
            let cond = self.or()?;
            if !self.eat_kw("then") {
                return Err(format!("case: expected `then` but found {}", self.near()));
            }
            arms.push((cond, self.or()?));
        }
        if arms.is_empty() {
            return Err(format!(
                "case: expected `when` but found {} (case when <condition> then <value> ... else <value> end)",
                self.near()
            ));
        }
        let other = if self.eat_kw("else") {
            Some(Box::new(self.or()?))
        } else {
            None
        };
        if !self.eat_kw("end") {
            return Err(format!(
                "case: expected `when`, `else` or `end` but found {}",
                self.near()
            ));
        }
        Ok(Expr::Case(arms, other))
    }
}

fn literal_number(n: &str) -> Result<Value, String> {
    if !n.contains('.')
        && let Ok(i) = n.parse::<i64>()
    {
        return Ok(Value::Int(i));
    }
    Value::decimal(n).ok_or_else(|| format!("`{n}` is not a number"))
}

/// Parses an expression or a condition.
pub fn parse(s: &str) -> Result<Expr, String> {
    let mut p = Parser {
        toks: tokenize(s)?,
        pos: 0,
        depth: 0,
        ops: 0,
    };
    if p.toks.is_empty() {
        return Err("the expression is empty".into());
    }
    let e = p.or()?;
    if p.pos < p.toks.len() {
        return Err(format!(
            "unexpected {} (join conditions with `and` / `or`, put operators between values)",
            p.near()
        ));
    }
    Ok(e)
}

static NULL: Value = Value::Null;

impl Expr {
    /// Replaces column names with indices and checks function arguments;
    /// errors name unknown columns.
    pub fn resolve(&mut self, schema: &Schema) -> Result<(), String> {
        match self {
            Expr::Lit(_) | Expr::Idx(..) => Ok(()),
            Expr::Col(name) => {
                let i = schema.index_of(name).ok_or_else(|| {
                    let mut msg = crate::suggest::unknown_column(name, schema);
                    if let Some(op) = name.chars().find(|c| OPERATORS.contains(*c)) {
                        msg.push_str(&format!(
                            "; to calculate, put spaces around `{op}`: `{}`",
                            name.replace(op, &format!(" {op} "))
                        ));
                    }
                    msg
                })?;
                *self = Expr::Idx(i, name.clone(), schema.fields[i].ty);
                Ok(())
            }
            Expr::Neg(e) | Expr::Not(e) | Expr::IsNull(e, _) => e.resolve(schema),
            Expr::Arith(a, _, b) | Expr::Compare(a, _, b) | Expr::Text(a, _, b, _) => {
                a.resolve(schema)?;
                b.resolve(schema)
            }
            Expr::Concat(v) | Expr::And(v) | Expr::Or(v) => {
                v.iter_mut().try_for_each(|e| e.resolve(schema))
            }
            Expr::In(a, list, _) => {
                a.resolve(schema)?;
                list.iter_mut().try_for_each(|e| e.resolve(schema))
            }
            Expr::Call(f, args) => {
                args.iter_mut().try_for_each(|e| e.resolve(schema))?;
                f.check(args)?;
                f.set_type(args);
                Ok(())
            }
            Expr::Bind(base, args, body) => {
                let mut fields = schema.fields.clone();
                *base = fields.len();
                for (name, value) in args {
                    value.resolve(schema)?;
                    fields.push(Field {
                        name: name.clone(),
                        ty: value.data_type(),
                        nullable: true,
                    });
                }
                body.resolve(&Schema::new(fields))
            }
            Expr::Case(arms, other) => {
                for (c, v) in arms {
                    c.resolve(schema)?;
                    v.resolve(schema)?;
                }
                match other {
                    Some(e) => e.resolve(schema),
                    None => Ok(()),
                }
            }
        }
    }

    /// The names of the columns used, each once.
    pub(crate) fn columns(&self) -> Vec<String> {
        fn walk(e: &Expr, out: &mut Vec<String>) {
            match e {
                Expr::Lit(_) => {}
                Expr::Col(n) | Expr::Idx(_, n, _) => {
                    if !out.contains(n) {
                        out.push(n.clone());
                    }
                }
                Expr::Neg(a) | Expr::Not(a) | Expr::IsNull(a, _) => walk(a, out),
                Expr::Arith(a, _, b) | Expr::Compare(a, _, b) | Expr::Text(a, _, b, _) => {
                    walk(a, out);
                    walk(b, out);
                }
                Expr::Concat(v) | Expr::And(v) | Expr::Or(v) | Expr::Call(_, v) => {
                    v.iter().for_each(|e| walk(e, out));
                }
                Expr::In(a, v, _) => {
                    walk(a, out);
                    v.iter().for_each(|e| walk(e, out));
                }
                Expr::Bind(_, args, body) => {
                    let mut inside = Vec::new();
                    walk(body, &mut inside);
                    for (_, v) in args {
                        walk(v, out);
                    }
                    for n in inside {
                        if !args.iter().any(|a| a.0 == n) && !out.contains(&n) {
                            out.push(n);
                        }
                    }
                }
                Expr::Case(arms, other) => {
                    for (c, v) in arms {
                        walk(c, out);
                        walk(v, out);
                    }
                    if let Some(e) = other {
                        walk(e, out);
                    }
                }
            }
        }
        let mut out = Vec::new();
        walk(self, &mut out);
        out
    }

    /// The type of the values (after [`Expr::resolve`]).
    pub fn data_type(&self) -> DataType {
        match self {
            Expr::Lit(v) => v.data_type().unwrap_or(DataType::String),
            Expr::Col(_) => DataType::String,
            Expr::Idx(_, _, t) => *t,
            Expr::Neg(e) => numeric(e.data_type()),
            Expr::Arith(a, op, b) => arith_type(a.data_type(), *op, b.data_type()),
            Expr::Concat(_) => DataType::String,
            Expr::Compare(..)
            | Expr::IsNull(..)
            | Expr::In(..)
            | Expr::Text(..)
            | Expr::And(_)
            | Expr::Or(_)
            | Expr::Not(_) => DataType::Boolean,
            Expr::Call(f, args) => f.result_type(args),
            Expr::Bind(_, _, body) => body.data_type(),
            Expr::Case(arms, other) => {
                let mut v: Vec<&Expr> = arms.iter().map(|(_, e)| e).collect();
                if let Some(e) = other {
                    v.push(e);
                }
                unify(&v)
            }
        }
    }

    /// Short text for messages: ``column `金額` `` or `` `1.1` ``.
    pub fn describe(&self) -> String {
        match self {
            Expr::Idx(_, n, _) | Expr::Col(n) => format!("column `{n}`"),
            Expr::Lit(v) => format!("`{v}`"),
            Expr::Call(f, _) => format!("{}()", f.name()),
            _ => "the value".into(),
        }
    }

    /// Evaluates a resolved condition. `Err`: the row cannot be checked (a
    /// number compared with text); the message names the column.
    pub fn eval(&self, row: &[Value]) -> Result<bool, String> {
        match self {
            Expr::Or(v) => {
                for e in v {
                    if e.eval(row)? {
                        return Ok(true);
                    }
                }
                Ok(false)
            }
            Expr::And(v) => {
                for e in v {
                    if !e.eval(row)? {
                        return Ok(false);
                    }
                }
                Ok(true)
            }
            Expr::Not(e) => Ok(!e.eval(row)?),
            Expr::Compare(a, op, b) => {
                let (x, y) = (a.value(row)?, b.value(row)?);
                Ok(match compare(a, &x, b, &y)? {
                    None => false,
                    Some(o) => match op {
                        Op::Eq => o == Ordering::Equal,
                        Op::Ne => o != Ordering::Equal,
                        Op::Lt => o == Ordering::Less,
                        Op::Le => o != Ordering::Greater,
                        Op::Gt => o == Ordering::Greater,
                        Op::Ge => o != Ordering::Less,
                    },
                })
            }
            Expr::IsNull(a, negated) => Ok(a.value(row)?.is_null() != *negated),
            Expr::In(a, list, negated) => {
                let v = a.value(row)?;
                if v.is_null() {
                    return Ok(false);
                }
                let mut found = false;
                for b in list {
                    if compare(a, &v, b, &*b.value(row)?)? == Some(Ordering::Equal) {
                        found = true;
                        break;
                    }
                }
                Ok(found != *negated)
            }
            Expr::Text(a, op, b, negated) => {
                let (x, y) = (a.value(row)?, b.value(row)?);
                if x.is_null() || y.is_null() {
                    return Ok(false);
                }
                let (x, y) = (x.to_string(), y.to_string());
                let hit = match op {
                    TextOp::Contains => x.contains(&y),
                    TextOp::StartsWith => x.starts_with(&y),
                    TextOp::EndsWith => x.ends_with(&y),
                };
                Ok(hit != *negated)
            }
            e => truth(e, &*e.value(row)?),
        }
    }

    /// Evaluates a resolved expression to a value.
    pub fn value<'r>(&self, row: &'r [Value]) -> Result<Cow<'r, Value>, String> {
        Ok(match self {
            Expr::Idx(i, _, _) => Cow::Borrowed(row.get(*i).unwrap_or(&NULL)),
            Expr::Lit(v) => Cow::Owned(v.clone()),
            Expr::Col(_) => Cow::Borrowed(&NULL),
            Expr::Neg(e) => {
                let v = e.value(row)?;
                Cow::Owned(match operand(e, &v)? {
                    None => Value::Null,
                    Some(Num::Wide(w)) => Value::Decimal(w.neg().to_string()),
                    Some(Num::Int(i)) => match i.checked_neg() {
                        Some(n) => Value::Int(n),
                        None => dec_value(-Decimal::from(i)),
                    },
                    Some(Num::Dec(d)) => dec_value(-d),
                    Some(Num::Float(f)) => Value::Float(-f),
                })
            }
            Expr::Arith(a, op, b) => {
                let (x, y) = (a.value(row)?, b.value(row)?);
                Cow::Owned(arith(a, &x, *op, b, &y)?)
            }
            Expr::Concat(parts) => {
                let mut s = String::new();
                for p in parts {
                    match &*p.value(row)? {
                        Value::Text(t) => s.push_str(t),
                        v => {
                            // Writing to a String does not fail.
                            let _ = write!(s, "{v}");
                        }
                    }
                }
                Cow::Owned(Value::Text(s))
            }
            Expr::Call(f, args) => Cow::Owned(f.call(args, row)?),
            Expr::Bind(base, args, body) => {
                let mut wider: Vec<Value> = row.iter().take(*base).cloned().collect();
                wider.resize(*base, Value::Null);
                for (_, value) in args {
                    let v = value.value(&wider)?.into_owned();
                    wider.push(v);
                }
                Cow::Owned(body.value(&wider)?.into_owned())
            }
            Expr::Case(arms, other) => {
                for (c, v) in arms {
                    if c.eval(row)? {
                        return v.value(row);
                    }
                }
                match other {
                    Some(e) => e.value(row)?,
                    None => Cow::Borrowed(&NULL),
                }
            }
            e => Cow::Owned(Value::Bool(e.eval(row)?)),
        })
    }
}

/// Truthiness of a value used as a condition.
pub(crate) fn truth(e: &Expr, v: &Value) -> Result<bool, String> {
    Ok(match v {
        Value::Bool(b) => *b,
        Value::Null => false,
        // A number: true unless zero, as in spreadsheets (Hop's Formula).
        Value::Int(i) => *i != 0,
        Value::Float(f) => *f != 0.0,
        Value::Decimal(d) => d
            .trim_start_matches('-')
            .bytes()
            .any(|b| (b'1'..=b'9').contains(&b)),
        v => match v.to_string().trim().to_ascii_lowercase().as_str() {
            "true" | "y" | "yes" | "1" => true,
            "false" | "n" | "no" | "0" | "" => false,
            other => {
                return Err(format!("{} is `{other}`, not true or false", e.describe()));
            }
        },
    })
}

/// A number while calculating.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Num {
    Int(i64),
    Dec(Decimal),
    Float(f64),
    /// More digits than a [`Decimal`] keeps; only arithmetic, `sum` and
    /// `avg` read these (see [`operand`]).
    Wide(Wide),
}

impl Num {
    pub(crate) fn dec(self) -> Option<Decimal> {
        match self {
            Num::Int(i) => Some(Decimal::from(i)),
            Num::Dec(d) => Some(d),
            Num::Float(f) => float_dec(f),
            Num::Wide(_) => None,
        }
    }

    /// The number with all its digits, for calculations a [`Decimal`] cannot
    /// hold.
    pub(crate) fn wide(self) -> Option<Wide> {
        match self {
            Num::Int(i) => Some(Wide::from_int(i)),
            Num::Dec(d) => Wide::parse(&dec_string(d)),
            Num::Wide(w) => Some(w),
            Num::Float(f) => float_dec(f).and_then(|d| Wide::parse(&dec_string(d))),
        }
    }

    pub(crate) fn float(self) -> f64 {
        match self {
            Num::Int(i) => i as f64,
            Num::Float(f) => f,
            Num::Dec(d) => d.to_string().parse().unwrap_or(f64::NAN),
            Num::Wide(w) => w.to_f64(),
        }
    }

    pub(crate) fn value(self) -> Value {
        match self {
            Num::Int(i) => Value::Int(i),
            Num::Dec(d) => dec_value(d),
            Num::Float(f) => Value::Float(f),
            Num::Wide(w) => Value::Decimal(w.to_string()),
        }
    }
}

/// A decimal as a value: plain digits, no exponent.
pub(crate) fn dec_value(d: Decimal) -> Value {
    Value::Decimal(dec_string(d))
}

/// `d.to_string()`, without the formatter for the usual sizes.
fn dec_string(d: Decimal) -> String {
    let mantissa = d.mantissa();
    let scale = d.scale() as usize;
    // Zero is left to `Display`, which decides about its sign.
    let Some(mut n) = u64::try_from(mantissa.unsigned_abs())
        .ok()
        .filter(|&n| n != 0)
    else {
        return d.to_string();
    };
    // 28 places, 20 digits, a point and a sign at most.
    let mut out = [0u8; 52];
    let mut start = out.len();
    let mut written = 0;
    // Every place after the point, and at least one digit before it.
    while n != 0 || written <= scale {
        if written == scale && scale != 0 {
            start -= 1;
            out[start] = b'.';
        }
        start -= 1;
        out[start] = b'0' + (n % 10) as u8;
        n /= 10;
        written += 1;
    }
    if mantissa < 0 {
        start -= 1;
        out[start] = b'-';
    }
    out[start..].iter().map(|&b| char::from(b)).collect()
}

/// A float as the decimal it is written as (`1234567890.1234567` keeps all
/// its digits).
pub(crate) fn float_dec(f: f64) -> Option<Decimal> {
    Decimal::from_str_exact(&format!("{f}"))
        .ok()
        .or_else(|| Decimal::try_from(f).ok())
}

/// A plain decimal, never rounded: `None` when it has more digits than can
/// be kept.
fn parse_dec(s: &str) -> Option<Decimal> {
    Decimal::from_str_exact(s).ok().or_else(|| {
        // Trailing zeros are not digits that would be lost.
        s.contains('.')
            .then(|| s.trim_end_matches('0').trim_end_matches('.'))
            .and_then(|t| Decimal::from_str_exact(t).ok())
    })
}

/// `mantissa / 10^scale`, dropping only zeros to make it fit.
fn fit(mut mantissa: i128, mut scale: u32) -> Option<Decimal> {
    loop {
        if let Ok(d) = Decimal::try_from_i128_with_scale(mantissa, scale) {
            return Some(d);
        }
        if scale == 0 || mantissa % 10 != 0 {
            return None;
        }
        mantissa /= 10;
        scale -= 1;
    }
}

/// `a + b` with every digit kept, or `None`.
pub(crate) fn exact_add(a: Decimal, b: Decimal) -> Option<Decimal> {
    let add = |a: Decimal, b: Decimal| {
        let scale = a.scale().max(b.scale());
        let at = |d: Decimal| {
            d.mantissa()
                .checked_mul(10i128.checked_pow(scale - d.scale())?)
        };
        fit(at(a)?.checked_add(at(b)?)?, scale)
    };
    add(a, b).or_else(|| add(a.normalize(), b.normalize()))
}

/// `a * b` with every digit kept, or `None`.
pub(crate) fn exact_mul(a: Decimal, b: Decimal) -> Option<Decimal> {
    if a.is_zero() || b.is_zero() {
        return Some(Decimal::ZERO);
    }
    let mul = |a: Decimal, b: Decimal| {
        fit(
            a.mantissa().checked_mul(b.mantissa())?,
            a.scale() + b.scale(),
        )
    };
    mul(a, b).or_else(|| mul(a.normalize(), b.normalize()))
}

/// A quotient kept to [`DIV_SCALE`] places, or to more when it is small, so
/// that it keeps its leading digits instead of becoming 0.
pub(crate) fn round_quotient(q: Decimal) -> Decimal {
    let tenth = Decimal::new(1, 1);
    let mut places = DIV_SCALE;
    let mut x = q.abs();
    while !x.is_zero() && x < tenth && places < 28 {
        x *= Decimal::TEN;
        places += 1;
    }
    q.round_dp_with_strategy(places, rust_decimal::RoundingStrategy::MidpointAwayFromZero)
        .normalize()
}

/// `x / y` (`y` not 0), kept as [`round_quotient`] does. A quotient too small
/// for 28 decimal places is an error, not a silent 0.
pub(crate) fn divide(x: Decimal, y: Decimal) -> Result<Decimal, String> {
    let q = x
        .checked_div(y)
        .ok_or("the result has more digits than can be kept (28 at most)")?;
    if q.is_zero() && !x.is_zero() {
        return Err(TOO_SMALL.into());
    }
    Ok(round_quotient(q))
}

/// Whether the quotient `q` of [`divide`] is the correctly rounded `x / y`.
/// A [`Decimal`] holds 28 digits, and [`divide`] rounds its quotient a second
/// time: that is exact only when enough digits lie behind the last place kept
/// to tell the quotient from a half, which takes about as many as the divisor
/// has. Else (very large or small quotients, long divisors) it is calculated
/// with 38 digits.
pub(crate) fn has_the_places(q: Decimal, x: Decimal, y: Decimal) -> bool {
    if x.is_zero() {
        return true;
    }
    let digits = |n: u128| i64::from(n.checked_ilog10().map_or(0, |d| d + 1));
    let q = q.abs();
    // Digits before the point, or the zeros behind it as a negative number.
    let whole = digits(q.mantissa().unsigned_abs()) - i64::from(q.scale());
    let places = i64::from(DIV_SCALE) - whole.min(0);
    let short = (i64::from(x.scale()) - i64::from(y.scale()) - places).max(0);
    // One of the 28 digits may not be there, and one is for the rounding.
    27 - whole.max(0) - places > digits(y.mantissa().unsigned_abs()) + short
}

const TOO_SMALL: &str = "the result is too small to keep (38 decimal places at most) and would \
                         become 0. Multiply before dividing, or use a float";

/// The value as a number; `Ok(None)` for NULL; `Err` names the expression.
pub(crate) fn num(e: &Expr, v: &Value) -> Result<Option<Num>, String> {
    let text = |t: &str| -> Option<Num> {
        let n = parse_number_cow(t.trim())
            .or_else(|| parse_leading_point(t).map(std::borrow::Cow::Owned))?;
        if !n.bytes().any(|b| b == b'.')
            && let Ok(i) = n.parse::<i64>()
        {
            return Some(Num::Int(i));
        }
        parse_dec(&n).map(Num::Dec)
    };
    let too_long = |s: &str| {
        format!(
            "{} is `{s}`, too many digits to calculate with (28 at most)",
            e.describe()
        )
    };
    Ok(Some(match v {
        Value::Null => return Ok(None),
        Value::Int(i) => Num::Int(*i),
        Value::Float(f) => Num::Float(*f),
        Value::Decimal(s) => match parse_dec(s) {
            Some(d) => Num::Dec(d),
            None => return Err(too_long(s)),
        },
        Value::Text(t) => match text(t) {
            Some(n) => n,
            None if t.trim().is_empty() => return Ok(None),
            None if parse_number_cow(t.trim()).is_some() => return Err(too_long(t)),
            None => return Err(format!("{} is `{t}`, not a number", e.describe())),
        },
        other => return Err(format!("{} is `{other}`, not a number", e.describe())),
    }))
}

/// [`num`] for arithmetic, `sum` and `avg`, which also take up to 38 digits.
pub(crate) fn operand(e: &Expr, v: &Value) -> Result<Option<Num>, String> {
    num(e, v).or_else(|error| {
        let text = match v {
            Value::Decimal(s) => Some(Cow::Borrowed(s.as_str())),
            Value::Text(t) => parse_number_cow(t.trim()),
            _ => None,
        };
        match text {
            Some(text) => Wide::parse(&text)
                .map(|w| Some(Num::Wide(w)))
                .ok_or_else(|| error.replace("(28 at most)", "(38 at most)")),
            None => Err(error),
        }
    })
}

/// The error of a calculation that needs more than 38 digits.
pub(crate) const TOO_MANY_DIGITS: &str = "the result has more digits than can be kept (38 at most)";

/// `a + b`, `a * b` and so on of numbers that are not floats: in a
/// [`Decimal`] when that holds them and the result, else with 38 digits.
pub(crate) fn exact(p: Num, op: Arith, q: Num) -> Result<Value, String> {
    if let (Some(x), Some(y)) = (p.dec(), q.dec()) {
        let r = match op {
            Arith::Add => exact_add(x, y),
            Arith::Sub => exact_add(x, -y),
            Arith::Mul => exact_mul(x, y),
            Arith::Div => divide(x, y).ok().filter(|q| has_the_places(*q, x, y)),
            Arith::Rem => x.checked_rem(y),
        };
        if let Some(r) = r {
            return Ok(dec_value(r));
        }
    }
    let (Some(x), Some(y)) = (p.wide(), q.wide()) else {
        return Err("number out of range".into());
    };
    let r = match op {
        Arith::Add => x.add(y),
        Arith::Sub => x.add(y.neg()),
        Arith::Mul => x.mul(y),
        Arith::Div => x.div(y, DIV_SCALE),
        Arith::Rem => x.rem(y),
    };
    match r {
        Ok(w) => Ok(Value::Decimal(w.to_string())),
        Err(wide::Error::TooLong) => Err(TOO_MANY_DIGITS.into()),
        Err(wide::Error::TooSmall) => Err(TOO_SMALL.into()),
    }
}

fn arith(a: &Expr, x: &Value, op: Arith, b: &Expr, y: &Value) -> Result<Value, String> {
    let (Some(p), Some(q)) = (operand(a, x)?, operand(b, y)?) else {
        return Ok(Value::Null);
    };
    let zero = || -> String {
        format!(
            "division by zero ({} is 0)",
            match b {
                Expr::Lit(_) => "the divisor".to_string(),
                _ => b.describe(),
            }
        )
    };
    if let (Num::Int(i), Num::Int(j)) = (p, q) {
        let r = match op {
            Arith::Add => i.checked_add(j),
            Arith::Sub => i.checked_sub(j),
            Arith::Mul => i.checked_mul(j),
            Arith::Rem if j == 0 => return Err(zero()),
            Arith::Rem => i.checked_rem(j),
            Arith::Div => None,
        };
        if let Some(r) = r {
            return Ok(Value::Int(r));
        }
    }
    if matches!(p, Num::Float(_)) || matches!(q, Num::Float(_)) {
        let (x, y) = (p.float(), q.float());
        return Ok(Value::Float(match op {
            Arith::Add => x + y,
            Arith::Sub => x - y,
            Arith::Mul => x * y,
            Arith::Div if y == 0.0 => return Err(zero()),
            Arith::Div => x / y,
            Arith::Rem if y == 0.0 => return Err(zero()),
            Arith::Rem => x % y,
        }));
    }
    let is_zero = match q {
        Num::Int(i) => i == 0,
        Num::Dec(d) => d.is_zero(),
        Num::Wide(w) => w.is_zero(),
        Num::Float(_) => false,
    };
    if matches!(op, Arith::Div | Arith::Rem) && is_zero {
        return Err(zero());
    }
    exact(p, op, q)
}

/// Decimal places kept by `/`.
pub const DIV_SCALE: u32 = 10;

/// A numeric type for an operand (text counts as a decimal).
pub(crate) fn numeric(t: DataType) -> DataType {
    match t {
        DataType::Integer | DataType::Float | DataType::Decimal { .. } => t,
        _ => DataType::Decimal {
            precision: 38,
            scale: DIV_SCALE as u8,
        },
    }
}

fn scale(t: DataType) -> u8 {
    match t {
        DataType::Decimal { scale, .. } => scale,
        _ => 0,
    }
}

fn arith_type(a: DataType, op: Arith, b: DataType) -> DataType {
    let (a, b) = (numeric(a), numeric(b));
    if a == DataType::Float || b == DataType::Float {
        return DataType::Float;
    }
    if a == DataType::Integer && b == DataType::Integer && op != Arith::Div {
        return DataType::Integer;
    }
    let s = match op {
        Arith::Add | Arith::Sub | Arith::Rem => scale(a).max(scale(b)),
        Arith::Mul => (scale(a) + scale(b)).min(28),
        Arith::Div => DIV_SCALE as u8,
    };
    DataType::Decimal {
        precision: 38,
        scale: s,
    }
}

/// One type for several possible results (`case`, `coalesce`, `if`):
/// numbers widen, a date and a timestamp make a timestamp, text written as
/// a value of the other type (`'0'`, `'2026-01-01'`) takes that type;
/// anything else is text.
pub(crate) fn unify(exprs: &[&Expr]) -> DataType {
    let typed: Vec<DataType> = exprs
        .iter()
        .filter(|e| !matches!(e, Expr::Lit(Value::Null) | Expr::Lit(Value::Text(_))))
        .map(|e| e.data_type())
        .collect();
    let texts: Vec<&str> = exprs
        .iter()
        .filter_map(|e| match e {
            Expr::Lit(Value::Text(t)) => Some(t.as_str()),
            _ => None,
        })
        .collect();
    let Some(&first) = typed.first() else {
        return DataType::String;
    };
    let mut t = first;
    for &u in &typed[1..] {
        t = match (t, u) {
            _ if t == u => t,
            (DataType::Float, x) | (x, DataType::Float) if is_num(x) => DataType::Float,
            (x, y) if is_num(x) && is_num(y) => DataType::Decimal {
                precision: 38,
                scale: scale(x).max(scale(y)),
            },
            (DataType::Date, DataType::Timestamp) | (DataType::Timestamp, DataType::Date) => {
                DataType::Timestamp
            }
            _ => return DataType::String,
        };
    }
    if texts
        .iter()
        .all(|s| conform(&Value::Text((*s).into()), t).is_some())
    {
        t
    } else {
        DataType::String
    }
}

fn is_num(t: DataType) -> bool {
    matches!(
        t,
        DataType::Integer | DataType::Float | DataType::Decimal { .. }
    )
}

/// [`conform`] taking the value: kept as it is when it already has the
/// type or can't be converted (no copy).
pub fn conform_into(v: Value, ty: DataType) -> Value {
    if v.is_null()
        || v.data_type() == Some(ty)
        || matches!((&v, ty), (Value::Decimal(_), DataType::Decimal { .. }))
    {
        return v;
    }
    conform(&v, ty).unwrap_or(v)
}

/// The value converted to `ty`, when it can be without losing anything
/// (`None` otherwise). NULL stays NULL.
pub fn conform(v: &Value, ty: DataType) -> Option<Value> {
    if v.is_null() {
        return Some(Value::Null);
    }
    if v.data_type() == Some(ty) || matches!((v, ty), (Value::Decimal(_), DataType::Decimal { .. }))
    {
        return Some(v.clone());
    }
    Some(match ty {
        DataType::String => Value::Text(v.to_string()),
        DataType::Integer => match v {
            Value::Decimal(s) => {
                let d = parse_dec(s)?;
                if !d.fract().is_zero() {
                    return None;
                }
                Value::Int(d.trunc().to_string().parse().ok()?)
            }
            Value::Text(t) => {
                let n = parse_number(t.trim())?;
                Value::Int(n.parse().ok()?)
            }
            _ => return None,
        },
        DataType::Decimal { .. } => match v {
            Value::Int(i) => Value::Decimal(i.to_string()),
            Value::Float(f) => dec_value(float_dec(*f)?),
            Value::Text(t) => Value::Decimal(parse_number(t.trim())?),
            _ => return None,
        },
        DataType::Float => match v {
            Value::Int(i) => Value::Float(*i as f64),
            Value::Decimal(s) => Value::Float(s.parse().ok()?),
            Value::Text(t) => Value::Float(parse_number(t.trim())?.parse().ok()?),
            _ => return None,
        },
        DataType::Date => match v {
            Value::Text(t) => Value::Date(parse_date(t)?),
            _ => return None,
        },
        DataType::Timestamp => match v {
            Value::Date(d) => Value::Timestamp(funcs::midnight(*d)),
            Value::Text(t) => match parse_timestamp(t) {
                Some(ts) => Value::Timestamp(ts),
                None => Value::Timestamp(funcs::midnight(parse_date(t)?)),
            },
            _ => return None,
        },
        DataType::Boolean => match v {
            Value::Text(t) => match t.trim().to_ascii_lowercase().as_str() {
                "true" | "y" | "yes" | "1" => Value::Bool(true),
                "false" | "n" | "no" | "0" => Value::Bool(false),
                _ => return None,
            },
            _ => return None,
        },
    })
}

/// The value as an exact decimal (`-12.5`), if it is a number.
fn number(v: &Value) -> Option<Cow<'_, str>> {
    match v {
        Value::Int(i) => Some(i.to_string().into()),
        Value::Decimal(s) => Some(s.as_str().into()),
        Value::Float(f) if f.is_finite() => Some(format!("{f}").into()),
        Value::Text(t) => parse_number_cow(t.trim()),
        _ => None,
    }
}

/// [`number`] when it is a whole number that fits in 64 bits.
fn whole(v: &Value) -> Option<i64> {
    match v {
        Value::Int(i) => Some(*i),
        Value::Decimal(s) => s.parse().ok(),
        Value::Text(t) => parse_number_cow(t.trim())?.parse().ok(),
        _ => None,
    }
}

fn is_number(v: &Value) -> bool {
    matches!(v, Value::Int(_) | Value::Decimal(_) | Value::Float(_))
}

fn compare(a: &Expr, x: &Value, b: &Expr, y: &Value) -> Result<Option<Ordering>, String> {
    if x.is_null() || y.is_null() {
        return Ok(None);
    }
    // A date, time or boolean column is compared as one, however the other
    // side is written (`'2026/1/5'`, `'Y'`). Empty text stays text.
    let dated = |v: &Value| matches!(v, Value::Date(_) | Value::Timestamp(_));
    let empty = |v: &Value| matches!(v, Value::Text(t) if t.is_empty());
    if (dated(x) || dated(y)) && !empty(x) && !empty(y) {
        return match (instant(x), instant(y)) {
            (Some(p), Some(q)) => Ok(Some(p.cmp(&q))),
            (None, _) => Err(mismatch(a, x, b, "date")),
            (_, None) => Err(mismatch(b, y, a, "date")),
        };
    }
    if (matches!(x, Value::Bool(_)) || matches!(y, Value::Bool(_))) && !empty(x) && !empty(y) {
        return match (boolean(x), boolean(y)) {
            (Some(p), Some(q)) => Ok(Some(p.cmp(&q))),
            (None, _) => Err(mismatch(a, x, b, "true or false value")),
            (_, None) => Err(mismatch(b, y, a, "true or false value")),
        };
    }
    if is_number(x) || is_number(y) {
        // Two whole numbers, the usual case, need no decimal text.
        if let (Some(p), Some(q)) = (whole(x), whole(y)) {
            return Ok(Some(p.cmp(&q)));
        }
        return match (number(x), number(y)) {
            (Some(p), Some(q)) => Ok(Some(decimal_cmp(&p, &q))),
            (None, _) => Err(format!(
                "{} is `{x}`, not a number (compared with {})",
                a.describe(),
                b.describe()
            )),
            (_, None) => Err(format!(
                "{} is `{y}`, not a number (compared with {})",
                b.describe(),
                a.describe()
            )),
        };
    }
    Ok(Some(x.to_string().cmp(&y.to_string())))
}

fn mismatch(at: &Expr, v: &Value, other: &Expr, kind: &str) -> String {
    format!(
        "{} is `{v}`, not a {kind} (compared with {})",
        at.describe(),
        other.describe()
    )
}

fn instant(v: &Value) -> Option<Timestamp> {
    match v {
        Value::Date(d) => Some(funcs::midnight(*d)),
        Value::Timestamp(t) => Some(*t),
        Value::Text(t) => parse_timestamp(t).or_else(|| parse_date(t).map(funcs::midnight)),
        _ => None,
    }
}

fn boolean(v: &Value) -> Option<bool> {
    match v {
        Value::Bool(b) => Some(*b),
        Value::Int(0) => Some(false),
        Value::Int(1) => Some(true),
        Value::Text(t) => match t.trim().to_ascii_lowercase().as_str() {
            "true" | "y" | "yes" | "1" => Some(true),
            "false" | "n" | "no" | "0" => Some(false),
            _ => None,
        },
        _ => None,
    }
}

/// Compares two plain decimals (`-12.50`, `3`) exactly.
pub fn decimal_cmp(a: &str, b: &str) -> Ordering {
    fn split(s: &str) -> (bool, &str, &str) {
        let (neg, s) = match s.strip_prefix('-') {
            Some(r) => (true, r),
            None => (false, s),
        };
        let (int, frac) = s.split_once('.').unwrap_or((s, ""));
        (neg, int.trim_start_matches('0'), frac.trim_end_matches('0'))
    }
    let (na, ia, fa) = split(a);
    let (nb, ib, fb) = split(b);
    let zero_a = ia.is_empty() && fa.is_empty();
    let zero_b = ib.is_empty() && fb.is_empty();
    let na = na && !zero_a;
    let nb = nb && !zero_b;
    let mag = ia
        .len()
        .cmp(&ib.len())
        .then_with(|| ia.cmp(ib))
        .then_with(|| fa.cmp(fb));
    match (na, nb) {
        (false, false) => mag,
        (true, true) => mag.reverse(),
        (true, false) => Ordering::Less,
        (false, true) => Ordering::Greater,
    }
}

#[cfg(test)]
#[path = "../tests/unit/expr_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "../tests/unit/expr_too_small.rs"]
mod too_small;
