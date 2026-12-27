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

use hoppin_core::data::{DataType, Schema, Value};
use hoppin_core::date::{Timestamp, parse_date, parse_timestamp};
use hoppin_core::number::{parse_leading_point, parse_number, parse_number_cow};
use rust_decimal::Decimal;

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
enum Tok {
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

fn tokenize(s: &str) -> Result<Vec<Tok>, String> {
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
            out.push(Tok::Sym(sym));
            it.next();
            it.next();
            continue;
        }
        if let Some(sym) = ["=", "<", ">", "(", ")", ",", "+", "-", "*", "/", "%"]
            .into_iter()
            .find(|t| t.starts_with(c))
        {
            out.push(Tok::Sym(sym));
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
            out.push(if c == '`' {
                Tok::Quoted(text)
            } else {
                Tok::Str(text)
            });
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
        out.push(if numeric {
            Tok::Num(word)
        } else {
            Tok::Word(word)
        });
    }
    Ok(out)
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
                Cow::Owned(match num(e, &v)? {
                    None => Value::Null,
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
}

impl Num {
    pub(crate) fn dec(self) -> Option<Decimal> {
        match self {
            Num::Int(i) => Some(Decimal::from(i)),
            Num::Dec(d) => Some(d),
            Num::Float(f) => float_dec(f),
        }
    }

    pub(crate) fn value(self) -> Value {
        match self {
            Num::Int(i) => Value::Int(i),
            Num::Dec(d) => dec_value(d),
            Num::Float(f) => Value::Float(f),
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

const TOO_SMALL: &str = "the result is too small to keep (28 decimal places at most) and would \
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

fn arith(a: &Expr, x: &Value, op: Arith, b: &Expr, y: &Value) -> Result<Value, String> {
    let (Some(p), Some(q)) = (num(a, x)?, num(b, y)?) else {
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
        let f = |n: Num| match n {
            Num::Int(i) => i as f64,
            Num::Float(f) => f,
            Num::Dec(d) => d.to_string().parse().unwrap_or(f64::NAN),
        };
        let (x, y) = (f(p), f(q));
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
    let (Some(x), Some(y)) = (p.dec(), q.dec()) else {
        return Err("number out of range".into());
    };
    let r = match op {
        Arith::Add => exact_add(x, y),
        Arith::Sub => exact_add(x, -y),
        Arith::Mul => exact_mul(x, y),
        Arith::Div if y.is_zero() => return Err(zero()),
        Arith::Div => return divide(x, y).map(dec_value),
        Arith::Rem if y.is_zero() => return Err(zero()),
        Arith::Rem => x.checked_rem(y),
    };
    r.map(dec_value)
        .ok_or_else(|| "the result has more digits than can be kept (28 at most)".into())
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
mod tests {
    use super::*;
    use hoppin_core::data::{DataType, Field};

    fn schema() -> Schema {
        Schema::new(
            ["金額", "区分", "備考", "有効", "売上 日"]
                .iter()
                .map(|n| Field::new(*n, DataType::String))
                .collect(),
        )
    }

    fn check(cond: &str, row: &[Value]) -> Result<bool, String> {
        let mut e = parse(cond)?;
        e.resolve(&schema())?;
        e.eval(row)
    }

    fn t(s: &str) -> Value {
        Value::Text(s.into())
    }

    #[test]
    fn conditions() {
        let row = [t("▲1,234"), t("A"), Value::Null, t("Y"), t("2026-11-30")];
        for (cond, want) in [
            ("金額 < 0", true),
            ("金額 >= -1234", true),
            ("金額 = -1234.00", true),
            ("区分 = 'A' and 金額 < 0", true),
            ("区分 in (\"B\", \"C\")", false),
            ("区分 not in (\"B\", \"C\")", true),
            ("備考 is null", true),
            ("備考 is not null or 区分 <> 'A'", false),
            ("not (区分 = 'A')", false),
            ("備考 = 'x'", false),
            ("有効", true),
            (
                "`売上 日` >= '2026-11-01' AND `売上 日` starts with '2026-11'",
                true,
            ),
            ("区分 contains 'A' and 区分 not ends with 'B'", true),
            ("金額 * 2 < -2000", true),
            ("abs(金額) > 1000 and length(区分) = 1", true),
        ] {
            assert_eq!(check(cond, &row), Ok(want), "{cond}");
        }
    }

    #[test]
    fn if_error_takes_the_second_value_when_the_first_fails() {
        let row = [t("▲1,234"), t("A"), Value::Null, t("Y"), t("2026-11-30")];
        assert_eq!(check("if_error(1 / 0, -1) = -1", &row), Ok(true));
        assert_eq!(check("if_error(金額, 0) < 0", &row), Ok(true));
        assert_eq!(check("if_error(備考, 'x') is null", &row), Ok(true));
    }

    #[test]
    fn row_errors() {
        let row = [t("abc"), t("A"), Value::Null, t("maybe"), t("")];
        let e = check("金額 > 0", &row).unwrap_err();
        assert!(e.contains("column `金額` is `abc`, not a number"), "{e}");
        assert!(
            check("有効", &row)
                .unwrap_err()
                .contains("not true or false")
        );
    }

    #[test]
    fn expressions_too_deep_to_walk_are_refused() {
        // On a thread as small as the server's.
        std::thread::Builder::new()
            .stack_size(2 * 1024 * 1024)
            .spawn(|| {
                let n = 100_000;
                for text in [
                    format!("{}1{}", "(".repeat(n), ")".repeat(n)),
                    format!("{}true", "not ".repeat(n)),
                    format!("{}1", "- ".repeat(n)),
                    vec!["1"; n].join(" + "),
                    vec!["1"; n].join(" * "),
                ] {
                    assert!(parse(&text).is_err());
                }
                parse(&format!("{}1{}", "(".repeat(90), ")".repeat(90))).unwrap();
                let calls = "hop_js('add', ".repeat(95);
                let calls = parse(&format!("{calls}'a'{}", ", 'b')".repeat(95))).unwrap();
                assert!(calls.value(&[]).is_ok());
                let long = parse(&vec!["1"; 500].join(" + ")).unwrap();
                assert!(long.value(&[]).is_ok());
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn friendly_parse_errors() {
        for (cond, msg) in [
            ("", "empty"),
            ("金額 >", "missing at the end"),
            ("金額 = 'x", "missing its closing '"),
            ("(金額 > 0", "expected `)`"),
            ("金額 > 0 区分 = 'A'", "join conditions with `and`"),
            ("金額 = null", "is null"),
            ("区分 in 'A'", "expected `(`"),
            ("rond(金額)", "did you mean `round`"),
            ("case 金額 end", "expected `when`"),
        ] {
            let e = parse(cond).unwrap_err();
            assert!(e.contains(msg), "{cond}: {e}");
        }
        let mut e = parse("金頟 > 0").unwrap();
        let err = e.resolve(&schema()).unwrap_err();
        assert!(err.contains("did you mean `金額`"), "{err}");
        let mut e = parse("金額*2").unwrap();
        let err = e.resolve(&schema()).unwrap_err();
        assert!(err.contains("put spaces around `*`: `金額 * 2`"), "{err}");
    }

    fn calc(expr: &str, row: &[Value]) -> Result<Value, String> {
        let mut e = parse(expr)?;
        e.resolve(&schema())?;
        e.value(row).map(|v| v.into_owned())
    }

    #[test]
    fn decimals_are_written_as_display_writes_them() {
        let mut state = 0x9e37_79b9_7f4a_7c15u64;
        for i in 0..200_000u32 {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            // Short and long mantissas, both signs, every scale.
            let mantissa = i128::from(state >> (state % 64)) * if i % 2 == 0 { 1 } else { -1 };
            let d = Decimal::from_i128_with_scale(mantissa, i % 29);
            assert_eq!(dec_string(d), d.to_string());
        }
        for scale in 0..29 {
            for m in [0, 1, -1, 10, -100, i128::from(u64::MAX), -(1i128 << 95) + 1] {
                let d = Decimal::from_i128_with_scale(m, scale);
                assert_eq!(dec_string(d), d.to_string());
            }
        }
        assert_eq!(
            dec_string(-Decimal::new(0, 2)),
            (-Decimal::new(0, 2)).to_string()
        );
    }

    #[test]
    fn arithmetic() {
        let row = [t("1,234"), t("3"), Value::Null, t("0"), t("x")];
        let d = |s: &str| Value::Decimal(s.into());
        assert_eq!(calc("金額 * 1.1", &row), Ok(d("1357.4")));
        assert_eq!(calc("金額 + 区分 * 2", &row), Ok(Value::Int(1240)));
        assert_eq!(calc("(金額 + 区分) * 2", &row), Ok(Value::Int(2474)));
        assert_eq!(calc("金額 - -1", &row), Ok(Value::Int(1235)));
        assert_eq!(calc("10 / 3", &row), Ok(d("3.3333333333")));
        assert_eq!(calc("10 / 4", &row), Ok(d("2.5")));
        assert_eq!(calc("7 % 3", &row), Ok(Value::Int(1)));
        assert_eq!(calc("金額 + 備考", &row), Ok(Value::Null));
        assert_eq!(calc("0.1 + 0.2", &row), Ok(d("0.3")));
        // Numbers as conditions: true unless zero (Hop's Formula AND(2; 3)).
        assert_eq!(calc("2 and 0.5", &row), Ok(Value::Bool(true)));
        assert_eq!(calc("2 and 0.0", &row), Ok(Value::Bool(false)));
        assert_eq!(calc("-3 or 0", &row), Ok(Value::Bool(true)));
        assert_eq!(
            calc("9223372036854775807 + 1", &row),
            Ok(d("9223372036854775808"))
        );
        assert!(
            calc("金額 / 有効", &row)
                .unwrap_err()
                .contains("division by zero (column `有効` is 0)")
        );
        assert!(
            calc("`売上 日` + 1", &row)
                .unwrap_err()
                .contains("column `売上 日` is `x`, not a number")
        );
        assert_eq!(calc("区分 || '-' || 備考", &row), Ok(t("3-")));
        assert_eq!(calc("金額 > 1000", &row), Ok(Value::Bool(true)));
        assert_eq!(
            calc(
                "case when 金額 > 1000 then '大' when 金額 > 100 then '中' else '小' end",
                &row
            ),
            Ok(t("大"))
        );
    }

    #[test]
    fn types() {
        let s = Schema::new(vec![
            Field::new("数量", DataType::Integer),
            Field::new(
                "単価",
                DataType::Decimal {
                    precision: 12,
                    scale: 2,
                },
            ),
            Field::new("名", DataType::String),
            Field::new("日", DataType::Date),
        ]);
        let ty = |e: &str| {
            let mut x = parse(e).unwrap();
            x.resolve(&s).unwrap();
            x.data_type()
        };
        let dec = |scale| DataType::Decimal {
            precision: 38,
            scale,
        };
        assert_eq!(ty("数量 * 2"), DataType::Integer);
        assert_eq!(ty("数量 * 単価"), dec(2));
        assert_eq!(ty("単価 * 1.08"), dec(4));
        assert_eq!(ty("数量 / 2"), dec(10));
        assert_eq!(ty("名 || 数量"), DataType::String);
        assert_eq!(ty("coalesce(数量, '0')"), DataType::Integer);
        assert_eq!(ty("coalesce(数量, 'なし')"), DataType::String);
        assert_eq!(ty("coalesce(日, '2026-01-01')"), DataType::Date);
        assert_eq!(ty("case when 数量 > 1 then 単価 else 0 end"), dec(2));
        assert_eq!(ty("数量 > 1"), DataType::Boolean);
    }

    #[test]
    fn decimals() {
        assert_eq!(decimal_cmp("10", "9.99"), Ordering::Greater);
        assert_eq!(decimal_cmp("-0", "0.0"), Ordering::Equal);
        assert_eq!(decimal_cmp("-2", "-10"), Ordering::Greater);
        assert_eq!(
            decimal_cmp("12345678901234567.1", "12345678901234567.09"),
            Ordering::Greater
        );
    }
}

#[cfg(test)]
mod too_small {
    use super::*;

    #[test]
    fn a_quotient_that_would_become_0_is_an_error() {
        let tiny = Decimal::new(1, 28);
        assert!(
            divide(tiny, Decimal::from(10))
                .unwrap_err()
                .contains("too small")
        );
        assert_eq!(divide(Decimal::ZERO, Decimal::from(10)), Ok(Decimal::ZERO));
        assert_eq!(divide(tiny, Decimal::ONE), Ok(tiny));
        // avg() of 1e-28 and 0 divides the sum by 2.
        assert!(divide(tiny, Decimal::from(2)).is_err_and(|e| e.contains("too small")));
    }
}
