//! Column type inference.
//!
//! Conservative on purpose: a value is only typed when the conversion is
//! lossless. Codes with leading zeros (`007`, `0120`) and very long digit
//! strings stay text, so postal codes, product codes and phone numbers are
//! never turned into numbers.

use std::fmt;

use hoppin_core::date::{parse_date, parse_timestamp};
use hoppin_core::locale::ValueFormat;
use hoppin_core::number::{DecimalMark, parse_number};
use serde::Serialize;

use crate::CsvOptions;

/// Inferred column type, from most to least specific.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ColumnType {
    /// Only NULL values seen.
    Empty,
    Boolean,
    Integer,
    Decimal,
    Date,
    Timestamp,
    String,
}

impl fmt::Display for ColumnType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            ColumnType::Empty => "empty",
            ColumnType::Boolean => "boolean",
            ColumnType::Integer => "integer",
            ColumnType::Decimal => "decimal",
            ColumnType::Date => "date",
            ColumnType::Timestamp => "timestamp",
            ColumnType::String => "string",
        })
    }
}

impl std::str::FromStr for ColumnType {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Ok(match s.to_ascii_lowercase().as_str() {
            "boolean" | "bool" => ColumnType::Boolean,
            "integer" | "int" => ColumnType::Integer,
            "decimal" | "number" | "numeric" => ColumnType::Decimal,
            "date" => ColumnType::Date,
            "timestamp" | "datetime" => ColumnType::Timestamp,
            "string" | "text" => ColumnType::String,
            _ => {
                return Err(format!(
                    "unknown type `{s}` (use string, integer, decimal, date, timestamp or boolean)"
                ));
            }
        })
    }
}

/// Whether a (trimmed, non-NULL) value can be read as `ty`.
pub fn fits(v: &str, ty: ColumnType) -> bool {
    match ty {
        ColumnType::String | ColumnType::Empty => true,
        ColumnType::Integer => classify(v) == ColumnType::Integer,
        ColumnType::Decimal => {
            matches!(classify(v), ColumnType::Integer | ColumnType::Decimal)
                || parse_number(v).is_some()
        }
        ColumnType::Date => parse_date(v).is_some(),
        ColumnType::Timestamp => parse_timestamp(v).is_some() || parse_date(v).is_some(),
        ColumnType::Boolean => classify(v) == ColumnType::Boolean,
    }
}

/// Like [`fits`], for values written in `format`.
pub fn fits_with(v: &str, ty: ColumnType, format: &ValueFormat) -> bool {
    if format.is_default() {
        return fits(v, ty);
    }
    match ty {
        ColumnType::String | ColumnType::Empty => true,
        ColumnType::Integer => classify_with(v, format) == ColumnType::Integer,
        ColumnType::Decimal => format.parse_number(v).is_some(),
        ColumnType::Date => format.parse_date(v).is_some(),
        ColumnType::Timestamp => {
            format.parse_timestamp(v).is_some() || format.parse_date(v).is_some()
        }
        ColumnType::Boolean => classify(v) == ColumnType::Boolean,
    }
}

impl ColumnType {
    /// The narrowest type that holds values of both types.
    pub fn merge(self, other: ColumnType) -> ColumnType {
        use ColumnType::*;
        match (self, other) {
            (a, b) if a == b => a,
            (Empty, x) | (x, Empty) => x,
            (Integer, Decimal) | (Decimal, Integer) => Decimal,
            (Date, Timestamp) | (Timestamp, Date) => Timestamp,
            _ => String,
        }
    }
}

/// Type of one non-NULL value (already trimmed).
pub fn classify(v: &str) -> ColumnType {
    if v.is_empty() {
        return ColumnType::String;
    }
    let b = v.as_bytes();
    if b[0].is_ascii_digit() || matches!(b[0], b'-' | b'+') {
        if is_integer(v) {
            return ColumnType::Integer;
        }
        if is_decimal(v) {
            return ColumnType::Decimal;
        }
    }
    if let Some(n) = parse_number(v) {
        // Business formats: 1,234 / (1,234) / ▲1,234 / ¥1,234.
        return if n.contains('.') {
            ColumnType::Decimal
        } else if n.trim_start_matches('-').len() <= 18 {
            ColumnType::Integer
        } else {
            ColumnType::String
        };
    }
    if matches!(v, "true" | "false" | "TRUE" | "FALSE" | "True" | "False") {
        return ColumnType::Boolean;
    }
    if parse_date(v).is_some() {
        return ColumnType::Date;
    }
    if parse_timestamp(v).is_some() {
        return ColumnType::Timestamp;
    }
    ColumnType::String
}

/// Like [`classify`], for values written in `format` (`1.234,56`,
/// `16.12.2026`).
pub fn classify_with(v: &str, format: &ValueFormat) -> ColumnType {
    if format.is_default() {
        return classify(v);
    }
    if v.is_empty() {
        return ColumnType::String;
    }
    let b = v.as_bytes();
    if (b[0].is_ascii_digit() || matches!(b[0], b'-' | b'+')) && is_integer(v) {
        return ColumnType::Integer;
    }
    if format.decimal == DecimalMark::Point
        && (b[0].is_ascii_digit() || matches!(b[0], b'-' | b'+'))
        && is_decimal(v)
    {
        return ColumnType::Decimal;
    }
    if let Some(n) = format.parse_number(v) {
        return if n.contains('.') {
            ColumnType::Decimal
        } else if n.trim_start_matches('-').len() <= 18 {
            ColumnType::Integer
        } else {
            ColumnType::String
        };
    }
    if matches!(v, "true" | "false" | "TRUE" | "FALSE" | "True" | "False") {
        return ColumnType::Boolean;
    }
    if format.parse_date(v).is_some() {
        return ColumnType::Date;
    }
    if format.parse_timestamp(v).is_some() {
        return ColumnType::Timestamp;
    }
    ColumnType::String
}

fn digits_ok(d: &str) -> bool {
    !d.is_empty() && d.bytes().all(|c| c.is_ascii_digit()) && (d == "0" || !d.starts_with('0'))
}

fn is_integer(v: &str) -> bool {
    let d = v.strip_prefix(['-', '+']).unwrap_or(v);
    d.len() <= 18 && digits_ok(d)
}

fn is_decimal(v: &str) -> bool {
    let d = v.strip_prefix(['-', '+']).unwrap_or(v);
    let Some((int, frac)) = d.split_once('.') else {
        return false;
    };
    int.len() + frac.len() <= 38
        && digits_ok(int)
        && !frac.is_empty()
        && frac.bytes().all(|c| c.is_ascii_digit())
}

/// Statistics for one column.
/// `str::trim`, decoding only the first and last characters: values
/// rarely start or end with whitespace.
fn trim(v: &str) -> &str {
    let mut chars = v.chars();
    match (chars.next(), chars.next_back()) {
        (Some(a), Some(b)) if a.is_whitespace() || b.is_whitespace() => v.trim(),
        (Some(a), None) if a.is_whitespace() => "",
        _ => v,
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct ColumnStats {
    pub name: String,
    #[serde(rename = "type")]
    pub ty: ColumnType,
    pub nulls: u64,
    pub values: u64,
    /// Longest value, in characters.
    pub max_chars: usize,
    /// Most significant digits in a number (integer and decimal columns),
    /// e.g. 5 for `-123.45`. With `max_scale`, gives an exact
    /// `NUMBER(precision, scale)`; values are never parsed as floats.
    pub max_precision: usize,
    /// Largest number of digits after the decimal point (decimal columns).
    pub max_scale: usize,
    /// Whether any value has non-ASCII characters.
    pub non_ascii: bool,
    /// Numbers written with separators, accounting negatives or currency
    /// signs (`1,234`, `(1,234)`, `▲1,234`, `¥1,234`); converted exactly on load.
    pub formatted_numbers: u64,
    /// The type was given by the user (`--type`) instead of inferred.
    pub overridden: bool,
    /// Values that do not fit an overridden type.
    pub type_errors: u64,
    /// Line of the first value that does not fit an overridden type.
    pub first_type_error_line: Option<u64>,
}

/// Accumulates column types over a stream of records.
#[derive(Debug, Clone)]
pub struct ColumnInference {
    columns: Vec<ColumnStats>,
}

impl ColumnInference {
    pub fn new(names: &[String]) -> ColumnInference {
        ColumnInference {
            columns: names
                .iter()
                .map(|n| ColumnStats {
                    name: n.clone(),
                    ty: ColumnType::Empty,
                    nulls: 0,
                    values: 0,
                    max_chars: 0,
                    max_precision: 0,
                    max_scale: 0,
                    non_ascii: false,
                    formatted_numbers: 0,
                    overridden: false,
                    type_errors: 0,
                    first_type_error_line: None,
                })
                .collect(),
        }
    }

    /// Fixes the type of a column instead of inferring it; values that do
    /// not fit are counted in `type_errors`. Fails for an unknown column.
    pub fn set_type(&mut self, name: &str, ty: ColumnType) -> Result<(), String> {
        let col = self
            .columns
            .iter_mut()
            .find(|c| c.name == name)
            .ok_or_else(|| format!("no column `{name}`"))?;
        col.ty = ty;
        col.overridden = true;
        Ok(())
    }

    pub fn add<S: AsRef<str>>(&mut self, fields: &[S], options: &CsvOptions) {
        self.add_at(0, fields, options);
    }

    /// Like [`add`](Self::add), with the row's line for error reports.
    pub fn add_at<S: AsRef<str>>(&mut self, line: u64, fields: &[S], options: &CsvOptions) {
        for (col, v) in self.columns.iter_mut().zip(fields) {
            let v = v.as_ref();
            // Trimmed once, for the NULL rule and the type checks.
            let t = trim(v);
            if options.null_values.iter().any(|n| n == t) {
                col.nulls += 1;
                continue;
            }
            col.values += 1;
            let ascii = v.is_ascii();
            col.non_ascii |= !ascii;
            let chars = if ascii { v.len() } else { v.chars().count() };
            col.max_chars = col.max_chars.max(chars);
            let format = &options.format;
            if col.overridden {
                if !fits_with(t, col.ty, format) {
                    col.type_errors += 1;
                    col.first_type_error_line.get_or_insert(line);
                }
                if !matches!(col.ty, ColumnType::Integer | ColumnType::Decimal) {
                    continue;
                }
            } else if col.ty == ColumnType::String {
                continue;
            }
            let ty = classify_with(t, format);
            if matches!(ty, ColumnType::Integer | ColumnType::Decimal) {
                // Plain numbers (the common case) are measured in place;
                // parse_number would return them unchanged, except that a
                // negative zero loses its sign.
                let owned;
                let plain =
                    is_integer(t) || (format.decimal == DecimalMark::Point && is_decimal(t));
                let digits = if plain {
                    let d = t.strip_prefix(['-', '+']).unwrap_or(t);
                    if t.starts_with('-') && d.bytes().all(|b| matches!(b, b'0' | b'.')) {
                        col.formatted_numbers += 1;
                    }
                    d
                } else {
                    owned = format.parse_number(t).unwrap_or_else(|| t.to_string());
                    if owned != t.strip_prefix('+').unwrap_or(t) {
                        col.formatted_numbers += 1;
                    }
                    owned.trim_start_matches('-')
                };
                let scale = digits.split_once('.').map_or(0, |(_, f)| f.len());
                let int = digits.split_once('.').map_or(digits, |(i, _)| i);
                let int_digits = if int == "0" { 0 } else { int.len() };
                col.max_scale = col.max_scale.max(scale);
                col.max_precision = col.max_precision.max(int_digits + scale).max(1);
            }
            if !col.overridden {
                col.ty = col.ty.merge(ty);
            }
        }
    }

    pub fn columns(&self) -> &[ColumnStats] {
        &self.columns
    }

    /// Splits the columns round-robin into `parts` inferences, with the
    /// original index of every column, for inferring columns on threads.
    pub(crate) fn split(self, parts: usize) -> Vec<(Vec<usize>, ColumnInference)> {
        let parts = parts.max(1);
        let mut out: Vec<(Vec<usize>, ColumnInference)> = (0..parts)
            .map(|_| {
                (
                    Vec::new(),
                    ColumnInference {
                        columns: Vec::new(),
                    },
                )
            })
            .collect();
        for (i, c) in self.columns.into_iter().enumerate() {
            let (idx, part) = &mut out[i % parts];
            idx.push(i);
            part.columns.push(c);
        }
        out
    }

    /// Puts columns from [`split`](Self::split) back in their order.
    pub(crate) fn join(parts: Vec<(Vec<usize>, ColumnInference)>) -> ColumnInference {
        let mut all: Vec<(usize, ColumnStats)> = parts
            .into_iter()
            .flat_map(|(idx, part)| idx.into_iter().zip(part.columns))
            .collect();
        all.sort_by_key(|(i, _)| *i);
        ColumnInference {
            columns: all.into_iter().map(|(_, c)| c).collect(),
        }
    }
}

#[cfg(test)]
#[path = "../tests/unit/infer_tests.rs"]
mod tests;
