//! Explicit year and date validation for guarded migration policies.
use crate::transform::{Outcome, Transform};
use hoppin_core::data::{DataError, DataType, Location, Row, Schema, Value};
use hoppin_core::date::Date;

pub fn parse_year(year: &str) -> Result<u16, String> {
    if year.len() != 4 || !year.bytes().all(|b| b.is_ascii_digit()) {
        return Err("year must resolve to four ASCII digits from 0001 to 9999".into());
    }
    let parsed = year.parse::<u16>().map_err(|_| "invalid year")?;
    if parsed == 0 {
        return Err("year must be at least 0001".into());
    }
    Ok(parsed)
}

/// Accept a fixed year or a single explicit runtime variable reference.
pub fn validate_year_spec(value: &str) -> Result<(), String> {
    if let Some(name) = value.strip_prefix("${").and_then(|v| v.strip_suffix('}')) {
        let mut bytes = name.bytes();
        if !bytes
            .next()
            .is_some_and(|b| b.is_ascii_alphabetic() || b == b'_')
            || !bytes.all(|b| b.is_ascii_alphanumeric() || b == b'_')
        {
            return Err("year variable must be a single ${NAME} reference".into());
        }
        Ok(())
    } else {
        parse_year(value).map(|_| ())
    }
}

fn date(value: &str) -> Option<Date> {
    let b = value.as_bytes();
    if b.len() != 10
        || !matches!(b[4], b'/' | b'-')
        || b[7] != b[4]
        || ![0, 1, 2, 3, 5, 6, 8, 9]
            .iter()
            .all(|&i| b[i].is_ascii_digit())
    {
        return None;
    }
    let year = value[0..4].parse().ok()?;
    let month = value[5..7].parse().ok()?;
    let day = value[8..10].parse().ok()?;
    Date::new(year, month, day)
}

pub struct HopYearGuard {
    field: String,
    year: u16,
    footer_values: Vec<String>,
    index: usize,
    width: usize,
}

impl HopYearGuard {
    pub fn new(field: &str, year: &str, footer_values: &[String]) -> Result<Self, String> {
        if field.is_empty() {
            return Err("date field must not be empty".into());
        }
        let year = parse_year(year)?;
        Ok(Self {
            field: field.into(),
            year,
            footer_values: footer_values.to_vec(),
            index: 0,
            width: 0,
        })
    }
}

impl Transform for HopYearGuard {
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        self.index = input.index_of(&self.field).ok_or_else(|| {
            DataError::new(
                Location::default(),
                format!("year guard: unknown date column `{}`", self.field),
            )
        })?;
        if input.fields[self.index].ty != DataType::String {
            return Err(DataError::new(
                Location::default(),
                "year guard: date column must be String",
            ));
        }
        if !self.footer_values.is_empty()
            && (input.fields.len() < 2
                || input
                    .fields
                    .iter()
                    .any(|field| field.ty != DataType::String))
        {
            return Err(DataError::new(
                Location::default(),
                "year guard: footer detection needs at least two String columns",
            ));
        }
        self.width = input.fields.len();
        Ok(input.clone())
    }
    fn apply(&mut self, row: Row) -> Result<Outcome, DataError> {
        let err = |message| DataError::new(Location::default().with_row(row.row), message);
        if row.values.len() != self.width {
            return Err(err("year guard: row width does not match schema"));
        }
        if !self.footer_values.is_empty() {
            if row
                .values
                .iter()
                .any(|v| !matches!(v, Value::Null | Value::Text(_)))
            {
                return Err(err(
                    "year guard: footer detection requires String or NULL values",
                ));
            }
            if let Some(Value::Text(first)) = row.values.first()
                && self.footer_values.contains(first)
                && row.values[1..].iter().all(|value| {
                    matches!(value, Value::Null) || matches!(value, Value::Text(s) if s.is_empty())
                })
            {
                return Ok(Outcome::Skip);
            }
        }
        let value = match &row.values[self.index] {
            Value::Text(value) if !value.is_empty() => value,
            Value::Null | Value::Text(_) => {
                return Err(err("year guard: required date is missing"));
            }
            _ => return Err(err("year guard: date value must be String")),
        };
        let date = date(value).ok_or_else(|| {
            err("year guard: invalid required date (expected YYYY/MM/DD or YYYY-MM-DD)")
        })?;
        if date.year == self.year {
            Ok(Outcome::Keep(row))
        } else {
            Ok(Outcome::Skip)
        }
    }
}

#[cfg(test)]
#[path = "../tests/unit/hop_year_guard_tests.rs"]
mod tests;
