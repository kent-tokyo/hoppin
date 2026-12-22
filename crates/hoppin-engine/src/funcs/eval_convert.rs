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
                let Some(n) = num(&args[0], &v)? else {
                    return Ok(Value::Null);
                };
                let Some(places) = c.int(1)? else {
                    return Ok(Value::Null);
                };
                if !(0..=28).contains(&places) {
                    return Err(format!(
                        "to_text(): the number of decimals must be 0 to 28, not {places}"
                    ));
                }
                if let Num::Float(f) = n
                    && f.is_nan()
                {
                    return Ok(Value::Text("NaN".into()));
                }
                let d = match n {
                    Num::Int(i) => Decimal::from(i),
                    Num::Dec(d) => d,
                    Num::Float(f) => Decimal::try_from(f)
                        .map_err(|_| "to_text(): the number is out of range".to_string())?,
                };
                let d =
                    d.round_dp_with_strategy(places as u32, RoundingStrategy::MidpointNearestEven);
                Value::Text(format!("{d:.prec$}", prec = places as usize))
            }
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
                match num(&args[0], &v)? {
                    None => Value::Null,
                    Some(n) => n.value(),
                }
            }
            F::ToBoolean => crate::transform::cast(&c.arg(0)?, DataType::Boolean)?,
            F::ToFloat => crate::transform::cast(&c.arg(0)?, DataType::Float)?,
            F::ToInteger => match c.int(0)? {
                Some(i) => Value::Int(i),
                None => Value::Null,
            },
            _ => unreachable!("not one of these functions"),
        })
    }
}
