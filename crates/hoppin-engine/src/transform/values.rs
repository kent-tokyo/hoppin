//! Steps that change values.

use std::borrow::Cow;

use hoppin_core::number::{parse_leading_point, parse_number_cow};
use hoppin_core::sql::has_offset;

use super::*;

/// Full-width ASCII → half-width, half-width katakana → full-width, in
/// every text value (or only the named columns).
pub struct NormalizeWidth {
    pub(super) names: Option<Vec<String>>,
    pub(super) indices: Vec<usize>,
}

impl NormalizeWidth {
    pub fn all() -> NormalizeWidth {
        NormalizeWidth {
            names: None,
            indices: Vec::new(),
        }
    }

    pub fn columns<S: Into<String>>(names: impl IntoIterator<Item = S>) -> NormalizeWidth {
        NormalizeWidth {
            names: Some(names.into_iter().map(Into::into).collect()),
            indices: Vec::new(),
        }
    }
}

impl Transform for NormalizeWidth {
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        self.indices = match &self.names {
            None => (0..input.len()).collect(),
            Some(names) => names
                .iter()
                .map(|n| input.index_of(n).ok_or_else(|| missing(n, input)))
                .collect::<Result<_, _>>()?,
        };
        Ok(input.clone())
    }

    fn apply(&mut self, mut row: Row) -> Result<Outcome, DataError> {
        for &i in &self.indices {
            if let Value::Text(s) = &row.values[i]
                && let std::borrow::Cow::Owned(n) = normalize_width(s)
            {
                row.values[i] = Value::Text(n);
            }
        }
        Ok(Outcome::Keep(row))
    }
}

/// Converts text values to typed values. A value that does not fit the
/// target type rejects the row (naming the column); nothing is rounded,
/// truncated or guessed.
pub struct Cast {
    pub(super) targets: Vec<(String, DataType)>,
    pub(super) resolved: Vec<(usize, DataType, String)>,
}

impl Cast {
    pub fn new<S: Into<String>>(targets: impl IntoIterator<Item = (S, DataType)>) -> Cast {
        Cast {
            targets: targets.into_iter().map(|(n, t)| (n.into(), t)).collect(),
            resolved: Vec::new(),
        }
    }
}

impl Transform for Cast {
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        let mut out = input.clone();
        self.resolved.clear();
        for (name, ty) in &self.targets {
            let i = input.index_of(name).ok_or_else(|| missing(name, input))?;
            out.fields[i].ty = *ty;
            self.resolved.push((i, *ty, name.clone()));
        }
        Ok(out)
    }

    fn apply(&mut self, mut row: Row) -> Result<Outcome, DataError> {
        for (i, ty, name) in &self.resolved {
            match cast(&row.values[*i], *ty) {
                Ok(v) => row.values[*i] = v,
                Err(reason) => {
                    let column = Some(name.clone());
                    return Ok(Outcome::Reject {
                        row,
                        reason,
                        column,
                    });
                }
            }
        }
        Ok(Outcome::Keep(row))
    }
}

/// A number in scientific notation (`1e3`, `-1.5E+05`, `2.5e-3`), as
/// databases, JSON and Excel exports write large or small floats, as
/// plain decimal text (`1000`, `-150000`, `0.0025`), exactly. `None` for
/// anything else. Only for explicit conversions (`cast`, `to_number`):
/// type detection keeps such values as text, so codes like `1E3` stay
/// codes.
pub fn parse_scientific(s: &str) -> Option<String> {
    let t = s.trim();
    let (mantissa, exp) = t.split_once(['e', 'E'])?;
    let m = mantissa.strip_prefix(['-', '+']).unwrap_or(mantissa);
    let (int, frac) = m.split_once('.').unwrap_or((m, ""));
    let e = exp.strip_prefix(['-', '+']).unwrap_or(exp);
    let digits = |x: &str| x.bytes().all(|b| b.is_ascii_digit());
    if int.is_empty() || !digits(int) || !digits(frac) || e.is_empty() || !digits(e) {
        return None;
    }
    let d = rust_decimal::Decimal::from_scientific(t).ok()?;
    Some(d.normalize().to_string())
}

/// Up to 18 ASCII digits with no leading zero, the form most numbers take:
/// read in one pass, with the same result as the general reading.
fn plain_integer(t: &[u8]) -> Option<i64> {
    if t.is_empty() || t.len() > 18 || (t[0] == b'0' && t.len() > 1) {
        return None;
    }
    t.iter().try_fold(0i64, |n, &b| {
        b.is_ascii_digit().then(|| n * 10 + i64::from(b - b'0'))
    })
}

/// Converts one value. NULL stays NULL.
pub fn cast(v: &Value, ty: DataType) -> Result<Value, String> {
    if v.is_null() {
        return Ok(Value::Null);
    }
    // Text is read as it is, without a copy (most values are text).
    let text: Cow<str> = match v {
        Value::Text(s) | Value::Decimal(s) => Cow::Borrowed(s),
        _ => Cow::Owned(v.to_string()),
    };
    let t = text.trim();
    let fail = || {
        let hint = if ty == DataType::Timestamp && has_offset(t) {
            " (it has a time zone offset; convert it with zoned_time(\"Asia/Tokyo\", column) in a calc step)"
        } else {
            ""
        };
        format!("`{text}` is not a valid {ty}{hint}")
    };
    Ok(match ty {
        DataType::String => Value::Text(text.into_owned()),
        // Y / N as Apache Hop writes booleans.
        DataType::Boolean => match t {
            "true" | "TRUE" | "True" | "1" | "Y" | "y" => Value::Bool(true),
            "false" | "FALSE" | "False" | "0" | "N" | "n" => Value::Bool(false),
            _ => return Err(fail()),
        },
        DataType::Integer => match v {
            Value::Int(i) => Value::Int(*i),
            _ => {
                if let Some(n) = plain_integer(text.as_bytes()) {
                    return Ok(Value::Int(n));
                }
                let n = parse_number_cow(t)
                    .or_else(|| parse_scientific(t).map(Cow::Owned))
                    .or_else(|| parse_leading_point(t).map(Cow::Owned))
                    .ok_or_else(fail)?;
                // `1.0` is a whole number, as databases write one.
                let whole = match n.split_once('.') {
                    Some((int, frac)) if frac.bytes().all(|b| b == b'0') => int,
                    _ => &n,
                };
                Value::Int(whole.parse().map_err(|_| fail())?)
            }
        },
        DataType::Decimal { precision, scale } => {
            // Business formats (1,234 / (1,234) / ▲1,234 / ¥1,234) are exact.
            let n = parse_number_cow(t)
                .or_else(|| parse_scientific(t).map(Cow::Owned))
                .or_else(|| parse_leading_point(t).map(Cow::Owned))
                .ok_or_else(fail)?;
            let Some(Value::Decimal(d)) = Value::decimal(&n) else {
                return Err(fail());
            };
            let digits = d.trim_start_matches('-');
            let (int, frac) = digits.split_once('.').unwrap_or((digits, ""));
            let int_digits = int.trim_start_matches('0').len();
            if frac.len() > scale as usize {
                return Err(format!(
                    "`{text}` has {} digits after the point, more than {ty} allows (no rounding)",
                    frac.len()
                ));
            }
            if int_digits > (precision - scale) as usize {
                return Err(format!("`{text}` is too large for {ty}"));
            }
            Value::Decimal(d)
        }
        DataType::Float => Value::Float(t.parse().map_err(|_| fail())?),
        DataType::Date => match v {
            Value::Date(d) => Value::Date(*d),
            _ => Value::Date(parse_date(t).ok_or_else(fail)?),
        },
        DataType::Timestamp => match v {
            Value::Timestamp(ts) => Value::Timestamp(*ts),
            _ => match parse_timestamp(t) {
                Some(ts) => Value::Timestamp(ts),
                None => {
                    let date = parse_date(t).ok_or_else(fail)?;
                    Value::Timestamp(hoppin_core::date::Timestamp {
                        date,
                        hour: 0,
                        minute: 0,
                        second: 0,
                        nanos: 0,
                    })
                }
            },
        },
    })
}

/// Sets columns from expressions ([`crate::expr`]): an existing column is
/// replaced, a new one is added at the end. Later expressions can use
/// columns set by earlier ones.
pub struct Calc {
    pub(super) columns: Vec<(String, String)>,
    pub(super) exprs: Vec<(Option<usize>, crate::expr::Expr, DataType, String)>,
}

impl Calc {
    /// `(column, expression)` pairs; checks the expressions' syntax.
    pub fn new(columns: Vec<(String, String)>) -> Result<Calc, String> {
        for (c, e) in &columns {
            crate::expr::parse(e).map_err(|err| format!("column `{c}`: {err}"))?;
        }
        Ok(Calc {
            columns,
            exprs: Vec::new(),
        })
    }
}

impl Transform for Calc {
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        let mut out = input.clone();
        self.exprs.clear();
        for (name, text) in &self.columns {
            let mut e = crate::expr::parse(text).map_err(|err| {
                DataError::new(Location::default(), format!("column `{name}`: {err}"))
            })?;
            e.resolve(&out).map_err(|err| {
                DataError::new(Location::default(), format!("column `{name}`: {err}"))
            })?;
            let ty = e.data_type();
            let at = out.index_of(name);
            match at {
                Some(i) => {
                    out.fields[i].ty = ty;
                    out.fields[i].nullable = true;
                }
                None => out.fields.push(Field {
                    name: name.clone(),
                    ty,
                    nullable: true,
                }),
            }
            self.exprs.push((at, e, ty, name.clone()));
        }
        Ok(out)
    }

    fn apply(&mut self, mut row: Row) -> Result<Outcome, DataError> {
        // Room for the appended columns at once, not one growth each.
        let appended = self.exprs.iter().filter(|e| e.0.is_none()).count();
        row.values.reserve_exact(appended);
        for (at, e, ty, name) in &self.exprs {
            // A column cleaned in place mostly has nothing to clean.
            if let Some(i) = *at
                && *ty == DataType::String
                && let Value::Text(text) = &row.values[i]
                && e.keeps(i, text)
            {
                continue;
            }
            let v = match e.value(&row.values) {
                Ok(v) => crate::expr::conform_into(v.into_owned(), *ty),
                Err(reason) => {
                    let column = reason
                        .split_once("column `")
                        .and_then(|(_, r)| r.split_once('`'))
                        .map(|(c, _)| c.to_string())
                        .unwrap_or_else(|| name.clone());
                    return Ok(Outcome::Reject {
                        row,
                        reason: format!("{name}: {reason}"),
                        column: Some(column),
                    });
                }
            };
            match at {
                Some(i) => row.values[*i] = v,
                None => row.values.push(v),
            }
        }
        Ok(Outcome::Keep(row))
    }
}

/// Replaces values by a table (Hop's Value Mapper): `"A" → "法人"`. The
/// key `""` matches NULL and empty text.
pub struct MapValues {
    pub(super) column: String,
    pub(super) to: Option<String>,
    pub(super) values: std::collections::HashMap<String, String>,
    pub(super) default: Option<String>,
    pub(super) source: usize,
    pub(super) target: Option<usize>,
}

impl MapValues {
    pub fn new(
        column: String,
        to: Option<String>,
        values: Vec<(String, String)>,
        default: Option<String>,
    ) -> MapValues {
        MapValues {
            column,
            to,
            values: values.into_iter().collect(),
            default,
            source: 0,
            target: None,
        }
    }
}

impl Transform for MapValues {
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        self.source = input
            .index_of(&self.column)
            .ok_or_else(|| missing(&self.column, input))?;
        let mut out = input.clone();
        match &self.to {
            None => {
                out.fields[self.source].ty = DataType::String;
                self.target = Some(self.source);
            }
            Some(to) => {
                if let Some(i) = input.index_of(to) {
                    out.fields[i].ty = DataType::String;
                    self.target = Some(i);
                } else {
                    out.fields.push(Field {
                        name: to.clone(),
                        ty: DataType::String,
                        nullable: true,
                    });
                    self.target = None;
                }
            }
        }
        Ok(out)
    }

    fn apply(&mut self, mut row: Row) -> Result<Outcome, DataError> {
        let v = &row.values[self.source];
        let key = v.to_string();
        let new = match self.values.get(&key) {
            Some(m) if m.is_empty() && key.is_empty() => Value::Null,
            Some(m) => Value::Text(m.clone()),
            None => match &self.default {
                Some(d) if !v.is_null() => Value::Text(d.clone()),
                _ if self.to.is_none() => Value::Text(key).pipe_null(v),
                _ => Value::Null,
            },
        };
        match self.target {
            Some(i) => row.values[i] = new,
            None => row.values.push(new),
        }
        Ok(Outcome::Keep(row))
    }
}

pub(super) trait PipeNull {
    fn pipe_null(self, original: &Value) -> Value;
}

/// Replaces NULL (and, for text columns, empty text) with a value given as
/// text and converted to each column's type.
pub struct IfNull {
    pub(super) columns: Vec<(String, String)>,
    pub(super) all: Option<String>,
    pub(super) resolved: Vec<(usize, Value, bool)>,
}

impl IfNull {
    pub fn new(columns: Vec<(String, String)>, all: Option<String>) -> IfNull {
        IfNull {
            columns,
            all,
            resolved: Vec::new(),
        }
    }
}

impl Transform for IfNull {
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        self.resolved.clear();
        let mut targets: Vec<(usize, &str)> = Vec::new();
        for (c, v) in &self.columns {
            let i = input.index_of(c).ok_or_else(|| missing(c, input))?;
            targets.push((i, v));
        }
        if let Some(all) = &self.all {
            for i in 0..input.len() {
                if !targets.iter().any(|(j, _)| *j == i) {
                    targets.push((i, all));
                }
            }
        }
        for (i, text) in targets {
            let f = &input.fields[i];
            let v = cast(&Value::Text(text.to_string()), f.ty).map_err(|e| {
                DataError::new(
                    Location::default(),
                    format!("column `{}` is {}: the value for NULL {e}", f.name, f.ty),
                )
            })?;
            self.resolved.push((i, v, f.ty == DataType::String));
        }
        Ok(input.clone())
    }

    fn apply(&mut self, mut row: Row) -> Result<Outcome, DataError> {
        for (i, v, text) in &self.resolved {
            let empty = match &row.values[*i] {
                Value::Null => true,
                Value::Text(s) => *text && s.is_empty(),
                _ => false,
            };
            if empty {
                row.values[*i] = v.clone();
            }
        }
        Ok(Outcome::Keep(row))
    }
}
