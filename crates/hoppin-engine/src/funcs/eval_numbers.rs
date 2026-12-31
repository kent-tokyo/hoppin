//! Rounding, arithmetic and random values.

use super::*;
use crate::expr::{Arith, exact, operand};

impl Func {
    pub(super) fn eval_numbers(&self, c: &Call) -> Result<Value, String> {
        let args = c.args;
        let row = c.row;
        Ok(match self.f {
            F::Round | F::RoundHalfEven | F::RoundUp | F::RoundDown | F::HopRound => {
                let v = c.arg(0)?;
                let Some(n) = operand(&args[0], &v)? else {
                    return Ok(Value::Null);
                };
                let places = match args.get(1) {
                    Some(_) => match c.int(1)? {
                        Some(p) => p,
                        None => return Ok(Value::Null),
                    },
                    None => 0,
                };
                let strategy = match self.f {
                    F::Round => RoundingStrategy::MidpointAwayFromZero,
                    F::RoundUp => RoundingStrategy::AwayFromZero,
                    F::RoundDown => RoundingStrategy::ToZero,
                    // Hop's ROUND_1 / ROUND_2 round a half upwards: 2.5 is 3
                    // and -2.5 is -2.
                    F::HopRound => {
                        let negative = match n {
                            Num::Int(i) => i < 0,
                            Num::Float(f) => f < 0.0,
                            Num::Dec(d) => d.is_sign_negative(),
                            Num::Wide(w) => w.is_negative(),
                        };
                        if negative {
                            RoundingStrategy::MidpointTowardZero
                        } else {
                            RoundingStrategy::MidpointAwayFromZero
                        }
                    }
                    _ => RoundingStrategy::MidpointNearestEven,
                };
                round(n, places, strategy)?
            }
            F::Floor | F::Ceil => {
                let v = c.arg(0)?;
                match operand(&args[0], &v)? {
                    None => Value::Null,
                    Some(Num::Int(i)) => Value::Int(i),
                    Some(Num::Float(f)) => Value::Float(if self.f == F::Floor {
                        f.floor()
                    } else {
                        f.ceil()
                    }),
                    Some(Num::Wide(w)) => wide_value(w.round(
                        0,
                        if self.f == F::Floor {
                            RoundingStrategy::ToNegativeInfinity
                        } else {
                            RoundingStrategy::ToPositiveInfinity
                        },
                    ))?,
                    Some(Num::Dec(d)) => dec_value(unsigned_zero(if self.f == F::Floor {
                        d.floor()
                    } else {
                        d.ceil()
                    })),
                }
            }
            F::Abs => {
                let v = c.arg(0)?;
                match operand(&args[0], &v)? {
                    None => Value::Null,
                    Some(Num::Int(i)) => match i.checked_abs() {
                        Some(a) => Value::Int(a),
                        None => dec_value(Decimal::from(i).abs()),
                    },
                    Some(Num::Float(f)) => Value::Float(f.abs()),
                    Some(Num::Dec(d)) => dec_value(d.abs()),
                    Some(Num::Wide(w)) if w.is_negative() => Value::Decimal(w.neg().to_string()),
                    Some(Num::Wide(w)) => Value::Decimal(w.to_string()),
                }
            }
            F::Power
                if exact_exponent(args).is_some() && self.data_type(args) != DataType::Float =>
            {
                // A whole-number exponent written in the expression: exact
                // (0.1 ^ 3 is 0.001, not 0.0010000000000000002).
                let n = exact_exponent(args).expect("checked");
                let v = args[0].value(row)?;
                match operand(&args[0], &v)? {
                    None => Value::Null,
                    Some(Num::Int(i)) => Value::Int(i.checked_pow(n).ok_or_else(|| {
                        format!("power(): {i} to the power {n} is too large for an integer")
                    })?),
                    Some(x) => {
                        let mut r = Num::Int(1);
                        for _ in 0..n {
                            let v = exact(r, Arith::Mul, x).map_err(|e| format!("power(): {e}"))?;
                            r = operand(&args[0], &v)?.ok_or("power(): not a number")?;
                        }
                        match r {
                            Num::Dec(d) => Num::Dec(d.normalize()).value(),
                            r => r.value(),
                        }
                    }
                }
            }
            F::Power => {
                let f = |i: usize| -> Result<Option<f64>, String> {
                    let v = args[i].value(row)?;
                    Ok(match num(&args[i], &v)? {
                        None => None,
                        Some(Num::Int(n)) => Some(n as f64),
                        Some(Num::Float(f)) => Some(f),
                        Some(Num::Dec(d)) => d.to_string().parse().ok(),
                        Some(Num::Wide(w)) => Some(w.to_f64()),
                    })
                };
                match (f(0)?, f(1)?) {
                    (Some(a), Some(b)) => {
                        let r = a.powf(b);
                        if !r.is_finite() {
                            return Err(format!("power(): {a} to the power {b} is not a number"));
                        }
                        Value::Float(r)
                    }
                    _ => Value::Null,
                }
            }
            F::Random => Value::Float(fastrand::f64()),
            F::RandomInt => Value::Int(i64::from(fastrand::i32(..))),
            // 26 characters of 0-9a-v (130 random bits in base 32, as Hop).
            F::RandomText => Value::Text(
                (0..26)
                    .map(|_| char::from_digit(fastrand::u32(0..32), 32).unwrap_or('0'))
                    .collect(),
            ),
            F::Uuid => Value::Text(uuid()),
            F::Fake => Value::Text(super::fake::value(&c.arg(0)?.to_string())?),
            F::Mod => {
                let e = Expr::Arith(
                    Box::new(args[0].clone()),
                    crate::expr::Arith::Rem,
                    Box::new(args[1].clone()),
                );
                e.value(row)?.into_owned()
            }
            // A comparison as in Apache Hop's Formula (a spreadsheet's).
            F::HopCompare => {
                let (a, b) = (c.arg(0)?, c.arg(2)?);
                let op = c.text(1)?.unwrap_or_default();
                let na = args.len() == 4 && matches!(c.arg(3)?, Value::Bool(true));
                if na && (a.is_null() || b.is_null()) {
                    return Ok(Value::Null);
                }
                Value::Bool(formula_compare(&a, &op, &b)?)
            }
            _ => unreachable!("not one of these functions"),
        })
    }
}

/// Numbers sort before text, and text before true and false. Text is
/// compared without letter case. An empty value is equal to empty text, is
/// ordered as zero among numbers, and equals no number.
fn formula_compare(a: &Value, op: &str, b: &Value) -> Result<bool, String> {
    use std::cmp::Ordering;
    let zero = Value::Int(0);
    let blank = Value::Text(String::new());
    // The value an empty one stands for beside `other`.
    let stand = |other: &Value| match other {
        Value::Null | Value::Text(_) => &blank,
        _ => &zero,
    };
    let x = if a.is_null() { stand(b) } else { a };
    let y = if b.is_null() { stand(a) } else { b };
    let number_beside_empty = (a.is_null() || b.is_null())
        && !matches!(x, Value::Text(_))
        && !matches!(y, Value::Text(_));
    let dated = |v: &Value| matches!(v, Value::Date(_) | Value::Timestamp(_));
    let order = match (x, y) {
        (Value::Text(p), Value::Text(q)) => p
            .chars()
            .flat_map(char::to_lowercase)
            .cmp(q.chars().flat_map(char::to_lowercase)),
        (Value::Bool(p), Value::Bool(q)) => p.cmp(q),
        (Value::Bool(_), _) => Ordering::Greater,
        (_, Value::Bool(_)) => Ordering::Less,
        (Value::Text(_), _) => Ordering::Greater,
        (_, Value::Text(_)) => Ordering::Less,
        // A date is after the empty value's zero.
        _ if dated(x) && b.is_null() => Ordering::Greater,
        _ if dated(y) && a.is_null() => Ordering::Less,
        // A date and the same day's midnight are equal.
        (Value::Date(p), Value::Timestamp(q)) => crate::funcs::midnight(*p).cmp(q),
        (Value::Timestamp(p), Value::Date(q)) => p.cmp(&crate::funcs::midnight(*q)),
        _ => crate::spill::cmp_values(x, y),
    };
    let equal = order == Ordering::Equal && !number_beside_empty;
    Ok(match op {
        "=" => equal,
        "<>" => !equal,
        "<" => order == Ordering::Less,
        ">" => order == Ordering::Greater,
        "<=" => order != Ordering::Greater,
        ">=" => order != Ordering::Less,
        other => return Err(format!("hop_compare(): unknown operator `{other}`")),
    })
}

/// A random (version 4) UUID.
pub(crate) fn uuid() -> String {
    let mut b = [0u8; 16];
    fastrand::fill(&mut b);
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let h: String = b.iter().map(|x| format!("{x:02x}")).collect();
    format!(
        "{}-{}-{}-{}-{}",
        &h[0..8],
        &h[8..12],
        &h[12..16],
        &h[16..20],
        &h[20..]
    )
}

/// A decimal has no `-0`.
pub(super) fn unsigned_zero(mut d: Decimal) -> Decimal {
    if d.is_zero() {
        d.set_sign_positive(true);
    }
    d
}
