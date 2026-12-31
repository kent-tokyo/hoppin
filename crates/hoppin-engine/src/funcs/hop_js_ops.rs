//! `hop_js(op, ...)`: operators and functions with the rules of Hop's
//! JavaScript (Rhino): empty values are `null` (0 in sums, "null" in text),
//! `+` joins text, `==` between two fields compares the objects, and a
//! field is true whenever it is not empty. Exact numbers stay exact.

use super::*;
use rust_decimal::prelude::{FromPrimitive, ToPrimitive};
use std::cmp::Ordering;

#[derive(Debug, Clone, Copy)]
enum N {
    Exact(Decimal),
    Float(f64),
}

impl N {
    fn f(self) -> f64 {
        match self {
            N::Exact(d) => d.to_f64().unwrap_or(f64::NAN),
            N::Float(f) => f,
        }
    }
    fn value(self) -> Value {
        match self {
            N::Exact(d) => dec_value(d),
            N::Float(f) => Value::Float(f),
        }
    }
}

const NAN: N = N::Float(f64::NAN);

fn temporal(v: &Value) -> bool {
    matches!(v, Value::Date(_) | Value::Timestamp(_))
}

fn no_date() -> String {
    "a date in JavaScript text or numbers depends on Java and the time zone; format it first".into()
}

fn parse_js_number(t: &str) -> N {
    let t = t.trim();
    if t.is_empty() {
        return N::Exact(Decimal::ZERO);
    }
    if let Some(Value::Decimal(s)) = Value::decimal(t)
        && let Ok(d) = s.parse::<Decimal>()
    {
        return N::Exact(d);
    }
    match t {
        "Infinity" | "+Infinity" => N::Float(f64::INFINITY),
        "-Infinity" => N::Float(f64::NEG_INFINITY),
        _ if t
            .bytes()
            .all(|b| b.is_ascii_digit() || b"+-.eE".contains(&b)) =>
        {
            N::Float(t.parse().unwrap_or(f64::NAN))
        }
        _ => NAN,
    }
}

/// JavaScript `ToNumber`.
fn number(v: &Value) -> Result<N, String> {
    Ok(match v {
        Value::Null => N::Exact(Decimal::ZERO),
        Value::Bool(b) => N::Exact(Decimal::from(u8::from(*b))),
        Value::Int(i) => N::Exact(Decimal::from(*i)),
        Value::Decimal(s) => parse_js_number(s),
        Value::Float(f) => N::Float(*f),
        Value::Text(t) => parse_js_number(t),
        Value::Date(_) | Value::Timestamp(_) => return Err(no_date()),
    })
}

/// How JavaScript writes a number.
fn js_number(x: f64) -> String {
    if x.is_nan() {
        "NaN".into()
    } else if x.is_infinite() {
        if x > 0.0 { "Infinity" } else { "-Infinity" }.into()
    } else if x == 0.0 {
        "0".into()
    } else if x.abs() >= 1e21 || x.abs() < 1e-6 {
        let s = format!("{x:e}");
        match s.split_once('e') {
            Some((m, e)) if !e.starts_with('-') => format!("{m}e+{e}"),
            _ => s,
        }
    } else {
        x.to_string()
    }
}

fn js_text(v: &Value) -> Result<String, String> {
    Ok(match v {
        Value::Null => "null".into(),
        Value::Bool(b) => b.to_string(),
        Value::Int(i) => i.to_string(),
        Value::Decimal(s) => match s.parse::<Decimal>() {
            Ok(d) => {
                let d = d.normalize();
                let x = d.to_f64().unwrap_or(0.0);
                if x.abs() >= 1e21 || (x != 0.0 && x.abs() < 1e-6) {
                    js_number(x)
                } else if d.is_zero() {
                    "0".into()
                } else {
                    d.to_string()
                }
            }
            Err(_) => s.clone(),
        },
        Value::Float(f) => js_number(*f),
        Value::Text(t) => t.clone(),
        Value::Date(_) | Value::Timestamp(_) => return Err(no_date()),
    })
}

fn truthy(v: &Value, boxed: bool) -> bool {
    match v {
        Value::Null => false,
        // A field is an object, so it is true whatever it holds.
        _ if boxed => true,
        Value::Bool(b) => *b,
        Value::Int(i) => *i != 0,
        Value::Decimal(s) => s.parse::<Decimal>().is_ok_and(|d| !d.is_zero()),
        Value::Float(f) => *f != 0.0 && !f.is_nan(),
        Value::Text(t) => !t.is_empty(),
        _ => true,
    }
}

fn num_cmp(a: N, b: N) -> Option<Ordering> {
    match (a, b) {
        (N::Exact(x), N::Exact(y)) => Some(x.cmp(&y)),
        _ => a.f().partial_cmp(&b.f()),
    }
}

/// `==` and `===`; `flags` says which sides are fields (1 left, 2 right).
fn equal(a: &Value, b: &Value, flags: i64, strict: bool) -> Result<bool, String> {
    if a.is_null() || b.is_null() {
        return Ok(a.is_null() && b.is_null());
    }
    // Two objects are equal only if they are the same object; `===` never
    // matches an object with a plain value.
    if flags == 3 || (strict && flags != 0) {
        return Ok(false);
    }
    if temporal(a) || temporal(b) {
        return Err(no_date());
    }
    Ok(match (a, b) {
        (Value::Text(x), Value::Text(y)) => x == y,
        (Value::Bool(x), Value::Bool(y)) => x == y,
        _ if strict && (matches!(a, Value::Text(_)) != matches!(b, Value::Text(_))) => false,
        _ if strict && (matches!(a, Value::Bool(_)) != matches!(b, Value::Bool(_))) => false,
        _ => num_cmp(number(a)?, number(b)?) == Some(Ordering::Equal),
    })
}

fn relation(a: &Value, b: &Value, op: &str) -> Result<bool, String> {
    let order = match (a, b) {
        (Value::Text(x), Value::Text(y)) => Some(x.encode_utf16().cmp(y.encode_utf16())),
        _ if temporal(a) && temporal(b) => {
            let at = |v: &Value| match v {
                Value::Date(d) => crate::funcs::midnight(*d),
                Value::Timestamp(t) => *t,
                _ => unreachable!("temporal"),
            };
            Some(at(a).cmp(&at(b)))
        }
        _ => num_cmp(number(a)?, number(b)?),
    };
    Ok(order.is_some_and(|o| match op {
        "lt" => o == Ordering::Less,
        "gt" => o == Ordering::Greater,
        "le" => o != Ordering::Greater,
        _ => o != Ordering::Less,
    }))
}

fn arithmetic(a: &Value, b: &Value, op: &str) -> Result<Value, String> {
    let (x, y) = (number(a)?, number(b)?);
    if let (N::Exact(p), N::Exact(q)) = (x, y) {
        let exact = match op {
            "add" => p.checked_add(q),
            "sub" => p.checked_sub(q),
            "mul" => p.checked_mul(q),
            _ => None,
        };
        if let Some(d) = exact {
            return Ok(dec_value(d));
        }
    }
    let (p, q) = (x.f(), y.f());
    Ok(Value::Float(match op {
        "add" => p + q,
        "sub" => p - q,
        "mul" => p * q,
        "div" => p / q,
        _ => p % q,
    }))
}

/// The number at the start of `t`, as `parseFloat` reads it.
fn leading(t: &str, integer: bool) -> N {
    let t = t.trim_start();
    let b = t.as_bytes();
    let mut i = usize::from(matches!(b.first(), Some(b'+' | b'-')));
    if !integer && t[i..].starts_with("Infinity") {
        return parse_js_number(&t[..i + 8]);
    }
    let digits = |i: &mut usize| {
        let start = *i;
        while b.get(*i).is_some_and(u8::is_ascii_digit) {
            *i += 1;
        }
        *i > start
    };
    let mut any = digits(&mut i);
    if !integer {
        if b.get(i) == Some(&b'.') {
            i += 1;
            any |= digits(&mut i);
        }
        if any && matches!(b.get(i), Some(b'e' | b'E')) {
            let mut j = i + 1;
            j += usize::from(matches!(b.get(j), Some(b'+' | b'-')));
            if digits(&mut j) {
                i = j;
            }
        }
    }
    if !any {
        return NAN;
    }
    parse_js_number(t[..i].trim_start_matches('+').trim_end_matches('.'))
}

/// `#,##0.###`, half even: Java's default number format.
fn num2str(x: N) -> Result<String, String> {
    let d = match x {
        N::Exact(d) => d,
        N::Float(f) if f.is_nan() => return Err("num2str(): the value is not a number".into()),
        N::Float(f) => Decimal::from_f64(f).ok_or("num2str(): the number is out of range")?,
    };
    let d = d
        .round_dp_with_strategy(3, RoundingStrategy::MidpointNearestEven)
        .normalize();
    let text = d.abs().to_string();
    let (whole, fraction) = text.split_once('.').unwrap_or((&text, ""));
    let mut out = String::new();
    if d.is_sign_negative() && !d.is_zero() {
        out.push('-');
    }
    for (i, c) in whole.chars().enumerate() {
        if i > 0 && (whole.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    if !fraction.is_empty() {
        out.push('.');
        out.push_str(fraction);
    }
    Ok(out)
}

fn rounding(x: N, op: &str) -> Value {
    match x {
        N::Exact(d) => dec_value(match op {
            "round" => (d + Decimal::new(5, 1)).floor(),
            "floor" => d.floor(),
            "ceil" => d.ceil(),
            _ => d.abs(),
        }),
        N::Float(f) => Value::Float(match op {
            "round" => (f + 0.5).floor(),
            "floor" => f.floor(),
            "ceil" => f.ceil(),
            _ => f.abs(),
        }),
    }
}

/// The value a script leaves in an Integer field (Java's `longValue`).
fn to_integer(v: &Value) -> Result<Value, String> {
    Ok(match v {
        Value::Null => Value::Null,
        Value::Int(i) => Value::Int(*i),
        Value::Float(f) => Value::Int(*f as i64),
        Value::Decimal(_) => match number(v)? {
            N::Exact(d) => Value::Int(
                d.trunc()
                    .to_i64()
                    .ok_or_else(|| format!("`{v}` is too large for an Integer"))?,
            ),
            N::Float(f) => Value::Int(f as i64),
        },
        Value::Text(t) => Value::Int(
            t.trim()
                .parse()
                .map_err(|_| format!("`{t}` is not a whole number"))?,
        ),
        _ => return Err(format!("`{v}` is not a number")),
    })
}

impl Func {
    pub(super) fn eval_js(&self, c: &Call) -> Result<Value, String> {
        let op = c.text(0)?.unwrap_or_default();
        let a = c.arg(1)?;
        // `hop_js` takes 2 to 4 values; how many depends on the operator.
        let arg = |i: usize| match c.args.get(i) {
            Some(_) => c.arg(i),
            None => Err(format!("hop_js(): `{op}` needs another value")),
        };
        let flag = |i: usize| -> Result<i64, String> {
            Ok(match c.args.get(i) {
                Some(_) => c.int(i)?.unwrap_or(0),
                None => 0,
            })
        };
        Ok(match op.as_str() {
            "add" => {
                let b = arg(2)?;
                if matches!(a, Value::Text(_)) || matches!(b, Value::Text(_)) {
                    Value::Text(js_text(&a)? + &js_text(&b)?)
                } else {
                    arithmetic(&a, &b, "add")?
                }
            }
            "sub" | "mul" | "div" | "mod" => arithmetic(&a, &arg(2)?, &op)?,
            "neg" => match number(&a)? {
                N::Exact(d) => dec_value(-d),
                N::Float(f) => Value::Float(-f),
            },
            "eq" | "seq" => Value::Bool(equal(&a, &arg(2)?, flag(3)?, op == "seq")?),
            "ne" | "sne" => Value::Bool(!equal(&a, &arg(2)?, flag(3)?, op == "sne")?),
            "lt" | "gt" | "le" | "ge" => Value::Bool(relation(&a, &arg(2)?, &op)?),
            "truthy" => Value::Bool(truthy(&a, flag(2)? != 0)),
            "or" => {
                if truthy(&a, flag(3)? != 0) {
                    a
                } else {
                    arg(2)?
                }
            }
            "and" => {
                if truthy(&a, flag(3)? != 0) {
                    arg(2)?
                } else {
                    a
                }
            }
            "str" => Value::Text(js_text(&a)?),
            "to_string" => match a {
                Value::Null => Value::Null,
                v => Value::Text(js_text(&v)?),
            },
            "to_integer" => to_integer(&a)?,
            "to_number" => match a {
                Value::Null => Value::Null,
                Value::Int(_) | Value::Decimal(_) => a,
                v => match number(&v)? {
                    N::Float(f) if !f.is_finite() => {
                        return Err(format!("the script gives {}, not a number", js_number(f)));
                    }
                    n => n.value(),
                },
            },
            "number" => match a {
                Value::Null => Value::Int(0),
                v => number(&v)?.value(),
            },
            "parse_int" => leading(&js_text(&a)?, true).value(),
            "parse_float" => leading(&js_text(&a)?, false).value(),
            "str2num" => match a {
                Value::Null => Value::Float(f64::NAN),
                v => match leading(&js_text(&v)?.replace(',', ""), false) {
                    N::Float(f) if f.is_nan() => {
                        return Err(format!("str2num(): `{v}` is not a number"));
                    }
                    n => n.value(),
                },
            },
            "num2str" => match a {
                Value::Null => Value::Null,
                v => Value::Text(num2str(number(&v)?)?),
            },
            "round" | "floor" | "ceil" | "abs" => rounding(number(&a)?, &op),
            other => return Err(format!("hop_js(): unknown operator `{other}`")),
        })
    }

    pub(super) fn js_type(args: &[Expr]) -> DataType {
        match args.first() {
            Some(Expr::Lit(Value::Text(op))) => match op.as_str() {
                "eq" | "seq" | "ne" | "sne" | "lt" | "gt" | "le" | "ge" | "truthy" => {
                    DataType::Boolean
                }
                "str" | "to_string" | "num2str" | "or" | "and" => DataType::String,
                "to_integer" => DataType::Integer,
                "add" if args[1..].iter().any(|a| a.data_type() == DataType::String) => {
                    DataType::String
                }
                _ => DataType::Float,
            },
            _ => DataType::String,
        }
    }
}
