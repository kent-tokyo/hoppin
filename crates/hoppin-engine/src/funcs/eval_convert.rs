//! NULL handling, choices and type conversions.

use super::*;

impl Func {
    pub(super) fn eval_convert(&self, c: &Call) -> Result<Value, String> {
        let args = c.args;
        let row = c.row;
        Ok(match self.f {
            F::Coalesce => {
                for a in args {
                    let v = a.value(row)?;
                    if !v.is_null() {
                        return Ok(v.into_owned());
                    }
                }
                Value::Null
            }
            F::HopEmptyToNull => match c.arg(0)? {
                Value::Text(s) if s.is_empty() => Value::Null,
                value => value,
            },
            F::HopTextInputString => {
                let (marker, default, trim) = self
                    .text_input
                    .as_ref()
                    .expect("prepared TextFileInput settings");
                hop_text_file::convert(c.arg(0)?, marker, default, trim)?
            }
            F::NullIf => {
                let v = c.arg(0)?;
                let same = crate::expr::Expr::Compare(
                    Box::new(args[0].clone()),
                    crate::expr::Op::Eq,
                    Box::new(args[1].clone()),
                )
                .eval(row)?;
                if same { Value::Null } else { v }
            }
            F::IfError => match c.arg(0) {
                Ok(v) => v,
                Err(_) => c.arg(1)?,
            },
            F::If => {
                if truth(&args[0], &c.arg(0)?)? {
                    c.arg(1)?
                } else {
                    c.arg(2)?
                }
            }
            F::HopNumberFormat => {
                let v = c.arg(0)?;
                if v.is_null() {
                    return Ok(Value::Null);
                }
                let mask = c.text(1)?.unwrap_or_default();
                let pattern = crate::hop_number_format::parse(&mask)
                    .ok_or_else(|| format!("number mask `{mask}` is not supported"))?;
                let (decimal, group) = (
                    c.text(2)?.unwrap_or_default(),
                    c.text(3)?.unwrap_or_default(),
                );
                Value::Text(
                    crate::hop_number_format::format(&v, &pattern, &decimal, &group)
                        .ok_or_else(|| format!("`{v}` is not a number"))?,
                )
            }
            F::ToText if args.len() == 2 => {
                // A number with exactly `places` decimals (60 -> "60.0").
                let v = c.arg(0)?;
                let Some(n) = crate::expr::operand(&args[0], &v)? else {
                    return Ok(Value::Null);
                };
                let Some(places) = c.int(1)? else {
                    return Ok(Value::Null);
                };
                if !(0..=38).contains(&places) {
                    return Err(format!(
                        "to_text(): the number of decimals must be 0 to 38, not {places}"
                    ));
                }
                if let Num::Float(f) = n
                    && f.is_nan()
                {
                    return Ok(Value::Text("NaN".into()));
                }
                if let Num::Wide(w) = n {
                    let w = wide_value(w.round(places, RoundingStrategy::MidpointNearestEven))?;
                    return Ok(Value::Text(padded(w.to_string(), places as usize)));
                }
                let d = match n {
                    Num::Int(i) => Decimal::from(i),
                    Num::Dec(d) => d,
                    Num::Float(f) => float_dec(f).ok_or("to_text(): the number is out of range")?,
                    Num::Wide(_) => unreachable!("returned above"),
                };
                let d =
                    d.round_dp_with_strategy(places as u32, RoundingStrategy::MidpointNearestEven);
                Value::Text(padded(d.to_string(), places as usize))
            }
            // Hop's format mask does nothing to a string; on another
            // value it would format it, so the run stops there.
            F::HopStringMask => match c.arg(0)? {
                v @ (Value::Null | Value::Text(_)) => v,
                v => {
                    return Err(format!(
                        "`{v}` is not a string: Hop would write it with the format mask, which is not applied"
                    ));
                }
            },
            F::ToText => match c.arg(0)? {
                Value::Null => Value::Null,
                v => Value::Text(v.to_string()),
            },
            F::ToNumber => {
                let v = c.arg(0)?;
                if let Value::Text(t) = &v
                    && let Some(n) = crate::transform::parse_scientific(t)
                    && let Some(d) = Value::decimal(&n)
                {
                    return Ok(d);
                }
                match crate::expr::operand(&args[0], &v)? {
                    None => Value::Null,
                    Some(n) => n.value(),
                }
            }
            // Hop: `Y`, `TRUE`, `YES`, `1` and numbers other than zero are
            // true; any other text is false.
            F::HopToBoolean => match c.arg(0)? {
                Value::Null => Value::Null,
                Value::Bool(b) => Value::Bool(b),
                Value::Int(i) => Value::Bool(i != 0),
                Value::Float(f) => Value::Bool(f.trunc() != 0.0),
                Value::Decimal(s) => Value::Bool(s.bytes().any(|b| matches!(b, b'1'..=b'9'))),
                Value::Text(t) if t.is_empty() => Value::Null,
                Value::Text(t) => Value::Bool(
                    ["y", "true", "yes", "1"]
                        .iter()
                        .any(|w| t.eq_ignore_ascii_case(w)),
                ),
                v => return Err(format!("`{v}` is not a true or false value")),
            },
            F::ToBoolean => crate::transform::cast(&c.arg(0)?, DataType::Boolean)?,
            F::ToFloat => crate::transform::cast(&c.arg(0)?, DataType::Float)?,
            F::HopDivide => {
                let (x, y) = (c.arg(0)?, c.arg(1)?);
                if let (Value::Int(x), Value::Int(y)) = (&x, &y) {
                    // Hop divides two Integers in whole numbers, towards zero.
                    let zero = || "division by zero".to_string();
                    return x.checked_div(*y).map(Value::Int).ok_or_else(zero);
                }
                crate::expr::Expr::Arith(
                    Box::new(args[0].clone()),
                    crate::expr::Arith::Div,
                    Box::new(args[1].clone()),
                )
                .value(row)?
                .into_owned()
            }
            // Hop converts a Number to an Integer by rounding a half upwards
            // and cuts the fraction off a BigNumber.
            F::HopToInteger => match c.arg(0)? {
                Value::Float(f) if f.is_finite() => Value::Int((f + 0.5).floor() as i64),
                v @ Value::Decimal(_) => match num(&args[0], &v)? {
                    Some(Num::Dec(d)) => d
                        .trunc()
                        .to_string()
                        .parse()
                        .map(Value::Int)
                        .map_err(|_| "the number is too large for an integer".to_string())?,
                    Some(n) => n.value(),
                    None => Value::Null,
                },
                v => crate::transform::cast(&v, DataType::Integer)?,
            },
            F::ToInteger => match c.int(0)? {
                Some(i) => Value::Int(i),
                None => Value::Null,
            },
            _ => unreachable!("not one of these functions"),
        })
    }
}

/// `n`, a plain number, with zeros added up to `places` places.
fn padded(mut n: String, places: usize) -> String {
    let have = n.find('.').map_or(0, |i| n.len() - i - 1);
    if have == 0 && places > 0 {
        n.push('.');
    }
    n.extend(std::iter::repeat_n('0', places.saturating_sub(have)));
    n
}
