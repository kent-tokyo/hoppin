//! Row conditions for filters: `金額 >= 0 and 区分 in ("A", "B")`.
//!
//! Grammar (keywords in any case):
//!
//! ```text
//! expr    = and ("or" and)*
//! and     = not ("and" not)*
//! not     = "not" not | "(" expr ")" | test
//! test    = operand ( op operand
//!                   | "is" ["not"] "null"
//!                   | ["not"] "in" "(" operand ("," operand)* ")"
//!                   | ["not"] ("contains" | "starts with" | "ends with") operand )
//!         | operand                       (a boolean column or true / false)
//! op      = "=" | "==" | "!=" | "<>" | "<" | "<=" | ">" | ">="
//! operand = column | `column with spaces` | "text" | 'text' | number | true | false | null
//! ```
//!
//! Numbers compare as exact decimals (business formats such as `1,234` or
//! `▲500` in the data count as numbers), everything else as text; dates
//! compare in ISO order. A comparison with NULL is false. Comparing a
//! number with a value that is not a number is an error for that row, so
//! the row is rejected (and reported) rather than silently dropped.

use std::cmp::Ordering;

use hoppin_core::data::{Schema, Value};
use hoppin_core::number::parse_number;

/// A parsed condition, before its columns are resolved.
#[derive(Debug, Clone, PartialEq)]
pub enum Expr {
    Or(Vec<Expr>),
    And(Vec<Expr>),
    Not(Box<Expr>),
    Compare(Operand, Op, Operand),
    IsNull(Operand, bool),
    In(Operand, Vec<Operand>, bool),
    Text(Operand, TextOp, Operand, bool),
    Truthy(Operand),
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
pub enum TextOp {
    Contains,
    StartsWith,
    EndsWith,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Operand {
    Column(String),
    /// Resolved column index (after [`Expr::resolve`]).
    Index(usize, String),
    Literal(Value),
}

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Word(String),
    Quoted(String),
    Str(String),
    Num(String),
    Sym(&'static str),
}

fn tokenize(s: &str) -> Result<Vec<Tok>, String> {
    let mut out = Vec::new();
    let mut it = s.char_indices().peekable();
    while let Some(&(i, c)) = it.peek() {
        if c.is_whitespace() {
            it.next();
            continue;
        }
        let two = s.get(i..i + 2).unwrap_or("");
        if let Some(sym) = ["<=", ">=", "<>", "!=", "=="]
            .into_iter()
            .find(|t| *t == two)
        {
            out.push(Tok::Sym(sym));
            it.next();
            it.next();
            continue;
        }
        if let Some(sym) = ["=", "<", ">", "(", ")", ","]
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
            if d.is_whitespace() || "=<>!(),\"'`".contains(d) {
                break;
            }
            word.push(d);
            it.next();
        }
        if word.is_empty() {
            return Err(format!("unexpected `{c}`"));
        }
        let numeric = word
            .strip_prefix('-')
            .unwrap_or(&word)
            .chars()
            .all(|d| d.is_ascii_digit() || d == '.')
            && word.chars().any(|d| d.is_ascii_digit());
        out.push(if numeric {
            Tok::Num(word)
        } else {
            Tok::Word(word)
        });
    }
    Ok(out)
}

struct Parser {
    toks: Vec<Tok>,
    pos: usize,
}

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

    fn eat_sym(&mut self, sym: &str) -> bool {
        let yes = matches!(self.toks.get(self.pos), Some(Tok::Sym(s)) if *s == sym);
        if yes {
            self.pos += 1;
        }
        yes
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
        if self.eat_kw("not") {
            return Ok(Expr::Not(Box::new(self.not()?)));
        }
        if self.eat_sym("(") {
            let e = self.or()?;
            if !self.eat_sym(")") {
                return Err(format!("expected `)` but found {}", self.near()));
            }
            return Ok(e);
        }
        self.test()
    }

    fn operand(&mut self) -> Result<Operand, String> {
        let t = self
            .toks
            .get(self.pos)
            .cloned()
            .ok_or("a column or value is missing at the end")?;
        let op = match t {
            Tok::Word(w) => match w.to_ascii_lowercase().as_str() {
                "true" => Operand::Literal(Value::Bool(true)),
                "false" => Operand::Literal(Value::Bool(false)),
                "null" => Operand::Literal(Value::Null),
                "and" | "or" | "not" | "is" | "in" | "contains" => {
                    return Err(format!("expected a column or value but found `{w}`"));
                }
                _ => Operand::Column(w),
            },
            Tok::Quoted(w) => Operand::Column(w),
            Tok::Str(s) => Operand::Literal(Value::Text(s)),
            Tok::Num(n) => Operand::Literal(
                Value::decimal(&n).ok_or_else(|| format!("`{n}` is not a number"))?,
            ),
            Tok::Sym(s) => return Err(format!("expected a column or value but found `{s}`")),
        };
        self.pos += 1;
        Ok(op)
    }

    fn test(&mut self) -> Result<Expr, String> {
        let left = self.operand()?;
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
                let right = self.operand()?;
                if matches!(left, Operand::Literal(Value::Null))
                    || matches!(right, Operand::Literal(Value::Null))
                {
                    return Err("compare with null using `is null` or `is not null`".into());
                }
                return Ok(Expr::Compare(left, op, right));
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
            return Ok(Expr::IsNull(left, negated));
        }
        let negated = self.eat_kw("not");
        if self.eat_kw("in") {
            if !self.eat_sym("(") {
                return Err(format!("expected `(` after `in` but found {}", self.near()));
            }
            let mut list = vec![self.operand()?];
            while self.eat_sym(",") {
                list.push(self.operand()?);
            }
            if !self.eat_sym(")") {
                return Err(format!(
                    "expected `,` or `)` in the list but found {}",
                    self.near()
                ));
            }
            return Ok(Expr::In(left, list, negated));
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
            return Ok(Expr::Text(left, op, self.operand()?, negated));
        }
        if negated {
            return Err(format!(
                "expected `in`, `contains`, `starts with` or `ends with` after `not` but found {}",
                self.near()
            ));
        }
        Ok(Expr::Truthy(left))
    }
}

/// Parses a condition.
pub fn parse(s: &str) -> Result<Expr, String> {
    let mut p = Parser {
        toks: tokenize(s)?,
        pos: 0,
    };
    if p.toks.is_empty() {
        return Err("the condition is empty".into());
    }
    let e = p.or()?;
    if p.pos < p.toks.len() {
        return Err(format!(
            "unexpected {} (join conditions with `and` / `or`)",
            p.near()
        ));
    }
    Ok(e)
}

impl Expr {
    /// Replaces column names with indices; errors name unknown columns.
    pub fn resolve(&mut self, schema: &Schema) -> Result<(), String> {
        let fix = |o: &mut Operand| -> Result<(), String> {
            if let Operand::Column(name) = o {
                let i = schema
                    .index_of(name)
                    .ok_or_else(|| crate::suggest::unknown_column(name, schema))?;
                *o = Operand::Index(i, name.clone());
            }
            Ok(())
        };
        match self {
            Expr::Or(v) | Expr::And(v) => v.iter_mut().try_for_each(|e| e.resolve(schema)),
            Expr::Not(e) => e.resolve(schema),
            Expr::Compare(a, _, b) | Expr::Text(a, _, b, _) => {
                fix(a)?;
                fix(b)
            }
            Expr::IsNull(a, _) | Expr::Truthy(a) => fix(a),
            Expr::In(a, list, _) => {
                fix(a)?;
                list.iter_mut().try_for_each(fix)
            }
        }
    }

    /// Evaluates a resolved condition. `Err`: the row cannot be compared
    /// (a number compared with text); the message names the column.
    pub fn eval(&self, row: &[Value]) -> Result<bool, String> {
        Ok(match self {
            Expr::Or(v) => {
                for e in v {
                    if e.eval(row)? {
                        return Ok(true);
                    }
                }
                false
            }
            Expr::And(v) => {
                for e in v {
                    if !e.eval(row)? {
                        return Ok(false);
                    }
                }
                true
            }
            Expr::Not(e) => !e.eval(row)?,
            Expr::Compare(a, op, b) => match compare(a, value(a, row), b, value(b, row))? {
                None => false,
                Some(o) => match op {
                    Op::Eq => o == Ordering::Equal,
                    Op::Ne => o != Ordering::Equal,
                    Op::Lt => o == Ordering::Less,
                    Op::Le => o != Ordering::Greater,
                    Op::Gt => o == Ordering::Greater,
                    Op::Ge => o != Ordering::Less,
                },
            },
            Expr::IsNull(a, negated) => value(a, row).is_null() != *negated,
            Expr::In(a, list, negated) => {
                let v = value(a, row);
                if v.is_null() {
                    return Ok(false);
                }
                let mut found = false;
                for b in list {
                    if compare(a, v, b, value(b, row))? == Some(Ordering::Equal) {
                        found = true;
                        break;
                    }
                }
                found != *negated
            }
            Expr::Text(a, op, b, negated) => {
                let (x, y) = (value(a, row), value(b, row));
                if x.is_null() || y.is_null() {
                    return Ok(false);
                }
                let (x, y) = (x.to_string(), y.to_string());
                let hit = match op {
                    TextOp::Contains => x.contains(&y),
                    TextOp::StartsWith => x.starts_with(&y),
                    TextOp::EndsWith => x.ends_with(&y),
                };
                hit != *negated
            }
            Expr::Truthy(a) => match value(a, row) {
                Value::Bool(b) => *b,
                Value::Null => false,
                v => match v.to_string().trim().to_ascii_lowercase().as_str() {
                    "true" | "y" | "yes" | "1" => true,
                    "false" | "n" | "no" | "0" | "" => false,
                    other => {
                        return Err(format!("{} is `{other}`, not true or false", name(a)));
                    }
                },
            },
        })
    }
}

static NULL: Value = Value::Null;

fn value<'a>(o: &'a Operand, row: &'a [Value]) -> &'a Value {
    match o {
        Operand::Index(i, _) => row.get(*i).unwrap_or(&NULL),
        Operand::Literal(v) => v,
        Operand::Column(_) => &NULL,
    }
}

fn name(o: &Operand) -> String {
    match o {
        Operand::Index(_, n) | Operand::Column(n) => format!("column `{n}`"),
        Operand::Literal(v) => format!("`{v}`"),
    }
}

/// The value as an exact decimal (`-12.5`), if it is a number.
fn number(v: &Value) -> Option<String> {
    match v {
        Value::Int(i) => Some(i.to_string()),
        Value::Decimal(s) => Some(s.clone()),
        Value::Float(f) if f.is_finite() => Some(format!("{f}")),
        Value::Text(t) => parse_number(t.trim()),
        _ => None,
    }
}

fn is_number(v: &Value) -> bool {
    matches!(v, Value::Int(_) | Value::Decimal(_) | Value::Float(_))
}

fn compare(a: &Operand, x: &Value, b: &Operand, y: &Value) -> Result<Option<Ordering>, String> {
    if x.is_null() || y.is_null() {
        return Ok(None);
    }
    if is_number(x) || is_number(y) {
        return match (number(x), number(y)) {
            (Some(p), Some(q)) => Ok(Some(decimal_cmp(&p, &q))),
            (None, _) => Err(format!(
                "{} is `{x}`, not a number (compared with {})",
                name(a),
                name(b)
            )),
            (_, None) => Err(format!(
                "{} is `{y}`, not a number (compared with {})",
                name(b),
                name(a)
            )),
        };
    }
    if let (Value::Bool(p), Value::Bool(q)) = (x, y) {
        return Ok(Some(p.cmp(q)));
    }
    Ok(Some(x.to_string().cmp(&y.to_string())))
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
        ] {
            assert_eq!(check(cond, &row), Ok(want), "{cond}");
        }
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
    fn friendly_parse_errors() {
        for (cond, msg) in [
            ("", "empty"),
            ("金額 >", "missing at the end"),
            ("金額 = 'x", "missing its closing '"),
            ("(金額 > 0", "expected `)`"),
            ("金額 > 0 区分 = 'A'", "join conditions with `and`"),
            ("金額 = null", "is null"),
            ("区分 in 'A'", "expected `(`"),
        ] {
            let e = parse(cond).unwrap_err();
            assert!(e.contains(msg), "{cond}: {e}");
        }
        let mut e = parse("金頟 > 0").unwrap();
        let err = e.resolve(&schema()).unwrap_err();
        assert!(err.contains("did you mean `金額`"), "{err}");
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
