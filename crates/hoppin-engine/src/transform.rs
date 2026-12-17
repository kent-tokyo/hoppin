//! Row transforms.

use hoppin_core::data::{DataError, DataType, Field, Location, Row, Schema, Value};
use hoppin_core::date::{parse_date, parse_timestamp};
use hoppin_core::number::parse_number;
use hoppin_encoding::normalize::normalize_width;

/// What a transform did with a row.
#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
    Keep(Row),
    /// Leave the row out on purpose (a filter); counted as skipped.
    Skip,
    /// The row cannot be processed; counted as rejected and kept.
    Reject {
        row: Row,
        reason: String,
        column: Option<String>,
    },
}

/// A step between reader and writer.
pub trait Transform {
    /// Schema of the rows this transform yields for `input`. Called once
    /// before any row; resolve column names here and fail on unknown ones.
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError>;

    fn apply(&mut self, row: Row) -> Result<Outcome, DataError>;
}

fn missing(name: &str, schema: &Schema) -> DataError {
    DataError::new(
        Location::default(),
        crate::suggest::unknown_column(name, schema),
    )
}

/// Keeps the named columns, in the given order.
pub struct Select {
    names: Vec<String>,
    indices: Vec<usize>,
}

impl Select {
    pub fn new<S: Into<String>>(names: impl IntoIterator<Item = S>) -> Select {
        Select {
            names: names.into_iter().map(Into::into).collect(),
            indices: Vec::new(),
        }
    }
}

impl Transform for Select {
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        self.indices = self
            .names
            .iter()
            .map(|n| input.index_of(n).ok_or_else(|| missing(n, input)))
            .collect::<Result<_, _>>()?;
        Ok(Schema::new(
            self.indices
                .iter()
                .map(|&i| input.fields[i].clone())
                .collect(),
        ))
    }

    fn apply(&mut self, row: Row) -> Result<Outcome, DataError> {
        let values = self
            .indices
            .iter()
            .map(|&i| row.values[i].clone())
            .collect();
        Ok(Outcome::Keep(Row {
            row: row.row,
            values,
        }))
    }
}

/// Renames columns: `(old, new)` pairs.
pub struct Rename {
    pairs: Vec<(String, String)>,
}

impl Rename {
    pub fn new<A: Into<String>, B: Into<String>>(
        pairs: impl IntoIterator<Item = (A, B)>,
    ) -> Rename {
        Rename {
            pairs: pairs
                .into_iter()
                .map(|(a, b)| (a.into(), b.into()))
                .collect(),
        }
    }
}

impl Transform for Rename {
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        let mut out = input.clone();
        for (old, new) in &self.pairs {
            let i = input.index_of(old).ok_or_else(|| missing(old, input))?;
            out.fields[i].name = new.clone();
        }
        Ok(out)
    }

    fn apply(&mut self, row: Row) -> Result<Outcome, DataError> {
        Ok(Outcome::Keep(row))
    }
}

/// Appends a column with the same value in every row, e.g. the period
/// column (`年月 = 202611`) for a monthly replace.
pub struct AddConstant {
    name: String,
    value: Value,
}

impl AddConstant {
    pub fn new(name: impl Into<String>, value: Value) -> AddConstant {
        AddConstant {
            name: name.into(),
            value,
        }
    }
}

impl Transform for AddConstant {
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        if input.index_of(&self.name).is_some() {
            return Err(DataError::new(
                Location::default(),
                format!("column `{}` already exists", self.name),
            ));
        }
        let mut out = input.clone();
        let ty = self.value.data_type().unwrap_or(DataType::String);
        out.fields.push(Field {
            name: self.name.clone(),
            ty,
            nullable: self.value.is_null(),
        });
        Ok(out)
    }

    fn apply(&mut self, mut row: Row) -> Result<Outcome, DataError> {
        row.values.push(self.value.clone());
        Ok(Outcome::Keep(row))
    }
}

/// Keeps rows for which the predicate is true; others are skipped.
pub struct Filter<F> {
    predicate: F,
}

impl<F: FnMut(&Row) -> bool> Filter<F> {
    pub fn new(predicate: F) -> Filter<F> {
        Filter { predicate }
    }
}

impl<F: FnMut(&Row) -> bool> Transform for Filter<F> {
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        Ok(input.clone())
    }

    fn apply(&mut self, row: Row) -> Result<Outcome, DataError> {
        Ok(if (self.predicate)(&row) {
            Outcome::Keep(row)
        } else {
            Outcome::Skip
        })
    }
}

/// Full-width ASCII → half-width, half-width katakana → full-width, in
/// every text value (or only the named columns).
pub struct NormalizeWidth {
    names: Option<Vec<String>>,
    indices: Vec<usize>,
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
    targets: Vec<(String, DataType)>,
    resolved: Vec<(usize, DataType, String)>,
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

/// Converts one value. NULL stays NULL.
pub fn cast(v: &Value, ty: DataType) -> Result<Value, String> {
    if v.is_null() {
        return Ok(Value::Null);
    }
    let text = v.to_string();
    let t = text.trim();
    let fail = || format!("`{text}` is not a valid {ty}");
    Ok(match ty {
        DataType::String => Value::Text(text.clone()),
        DataType::Boolean => match t {
            "true" | "TRUE" | "True" | "1" => Value::Bool(true),
            "false" | "FALSE" | "False" | "0" => Value::Bool(false),
            _ => return Err(fail()),
        },
        DataType::Integer => match v {
            Value::Int(i) => Value::Int(*i),
            _ => {
                let n = parse_number(t).ok_or_else(fail)?;
                Value::Int(n.parse().map_err(|_| fail())?)
            }
        },
        DataType::Decimal { precision, scale } => {
            // Business formats (1,234 / (1,234) / ▲1,234 / ¥1,234) are exact.
            let n = parse_number(t).ok_or_else(fail)?;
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

/// Drops the named columns.
pub struct Remove {
    names: Vec<String>,
    keep: Vec<usize>,
}

impl Remove {
    pub fn new<S: Into<String>>(names: impl IntoIterator<Item = S>) -> Remove {
        Remove {
            names: names.into_iter().map(Into::into).collect(),
            keep: Vec::new(),
        }
    }
}

impl Transform for Remove {
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        let mut drop = Vec::new();
        for n in &self.names {
            drop.push(input.index_of(n).ok_or_else(|| missing(n, input))?);
        }
        self.keep = (0..input.len()).filter(|i| !drop.contains(i)).collect();
        Ok(Schema::new(
            self.keep.iter().map(|&i| input.fields[i].clone()).collect(),
        ))
    }

    fn apply(&mut self, row: Row) -> Result<Outcome, DataError> {
        let mut values: Vec<Option<Value>> = row.values.into_iter().map(Some).collect();
        let values = self
            .keep
            .iter()
            .map(|&i| {
                values
                    .get_mut(i)
                    .and_then(Option::take)
                    .unwrap_or(Value::Null)
            })
            .collect();
        Ok(Outcome::Keep(Row {
            row: row.row,
            values,
        }))
    }
}

/// Keeps rows matching a condition ([`crate::expr`]); others are skipped.
/// A row the condition cannot be checked on (a number compared with text)
/// is rejected with the reason.
pub struct Where {
    expr: crate::expr::Expr,
}

impl Where {
    pub fn new(condition: &str) -> Result<Where, String> {
        Ok(Where {
            expr: crate::expr::parse(condition)?,
        })
    }
}

impl Transform for Where {
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        self.expr
            .resolve(input)
            .map_err(|e| DataError::new(Location::default(), e))?;
        Ok(input.clone())
    }

    fn apply(&mut self, row: Row) -> Result<Outcome, DataError> {
        Ok(match self.expr.eval(&row.values) {
            Ok(true) => Outcome::Keep(row),
            Ok(false) => Outcome::Skip,
            Err(reason) => Outcome::Reject {
                row,
                // The condition's messages start with the column they are about.
                column: reason
                    .strip_prefix("column `")
                    .and_then(|r| r.split_once('`'))
                    .map(|(c, _)| c.to_string()),
                reason,
            },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(s: &str) -> Value {
        Value::Text(s.into())
    }

    fn dec7() -> DataType {
        DataType::Decimal {
            precision: 7,
            scale: 2,
        }
    }

    #[test]
    fn casts() {
        let dec = DataType::Decimal {
            precision: 5,
            scale: 2,
        };
        assert_eq!(cast(&t("123.45"), dec), Ok(Value::Decimal("123.45".into())));
        assert!(
            cast(&t("123.456"), dec)
                .unwrap_err()
                .contains("no rounding")
        );
        assert!(cast(&t("1234.5"), dec).unwrap_err().contains("too large"));
        assert_eq!(cast(&t(" 42 "), DataType::Integer), Ok(Value::Int(42)));
        assert_eq!(cast(&t("▲1,234"), DataType::Integer), Ok(Value::Int(-1234)));
        assert_eq!(
            cast(&t("(1,234.50)"), dec7()),
            Ok(Value::Decimal("-1234.50".into()))
        );
        assert!(cast(&t("007"), DataType::Integer).is_err());
        assert!(cast(&t("１２"), DataType::Integer).is_err());
        assert_eq!(cast(&t("0"), DataType::Boolean), Ok(Value::Bool(false)));
        assert_eq!(
            cast(&t("R8.11.4"), DataType::Date),
            Ok(Value::Date(
                hoppin_core::date::Date::new(2026, 11, 4).unwrap()
            ))
        );
        assert_eq!(
            cast(&t("2026/11/04"), DataType::Timestamp)
                .unwrap()
                .to_string(),
            "2026-11-04 00:00:00"
        );
        assert_eq!(cast(&Value::Null, DataType::Integer), Ok(Value::Null));
        assert_eq!(cast(&Value::Int(7), DataType::String), Ok(t("7")));
    }

    #[test]
    fn rename_and_normalize() {
        let schema = Schema::new(vec![Field::new("ｺｰﾄﾞ", DataType::String)]);
        let mut r = Rename::new([("ｺｰﾄﾞ", "コード")]);
        assert_eq!(r.output_schema(&schema).unwrap().fields[0].name, "コード");
        let mut n = NormalizeWidth::all();
        n.output_schema(&schema).unwrap();
        let out = n
            .apply(Row {
                row: 1,
                values: vec![t("Ａ－００１ｶﾞ")],
            })
            .unwrap();
        assert_eq!(
            out,
            Outcome::Keep(Row {
                row: 1,
                values: vec![t("A-001ガ")]
            })
        );
    }

    #[test]
    fn duplicate_constant_column() {
        let schema = Schema::new(vec![Field::new("年月", DataType::String)]);
        assert!(
            AddConstant::new("年月", t("202611"))
                .output_schema(&schema)
                .is_err()
        );
    }
}
