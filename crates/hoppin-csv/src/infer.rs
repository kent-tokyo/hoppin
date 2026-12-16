//! Column type inference.
//!
//! Conservative on purpose: a value is only typed when the conversion is
//! lossless. Codes with leading zeros (`007`, `0120`) and very long digit
//! strings stay text, so postal codes, product codes and phone numbers are
//! never turned into numbers.

use std::fmt;

use hoppin_core::date::{parse_date, parse_timestamp};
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
                })
                .collect(),
        }
    }

    pub fn add(&mut self, fields: &[String], options: &CsvOptions) {
        for (col, v) in self.columns.iter_mut().zip(fields) {
            if options.is_null(v) {
                col.nulls += 1;
                continue;
            }
            col.values += 1;
            let ascii = v.is_ascii();
            col.non_ascii |= !ascii;
            let chars = if ascii { v.len() } else { v.chars().count() };
            col.max_chars = col.max_chars.max(chars);
            if col.ty == ColumnType::String {
                continue;
            }
            let t = v.trim();
            let ty = classify(t);
            if matches!(ty, ColumnType::Integer | ColumnType::Decimal) {
                let digits = t.trim_start_matches(['-', '+']);
                let scale = digits.split_once('.').map_or(0, |(_, f)| f.len());
                let int = digits.split_once('.').map_or(digits, |(i, _)| i);
                let int_digits = if int == "0" { 0 } else { int.len() };
                col.max_scale = col.max_scale.max(scale);
                col.max_precision = col.max_precision.max(int_digits + scale).max(1);
            }
            col.ty = col.ty.merge(ty);
        }
    }

    pub fn columns(&self) -> &[ColumnStats] {
        &self.columns
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values() {
        use ColumnType::*;
        for (v, want) in [
            ("0", Integer),
            ("-42", Integer),
            ("1500", Integer),
            ("007", String),
            ("0120444444", String),
            ("1234567890123456789", String),
            ("3.50", Decimal),
            ("-0.5", Decimal),
            ("1.", String),
            ("1,234", String),
            ("true", Boolean),
            ("2026/11/01", Date),
            ("20261101", Integer),
            ("令和8年11月4日", Date),
            ("2026-11-01 09:00:00", Timestamp),
            ("東京", String),
            ("１２３", String),
        ] {
            assert_eq!(classify(v), want, "{v}");
        }
    }

    #[test]
    fn widening() {
        let o = CsvOptions::default();
        let names: Vec<String> = ["a", "b", "c", "d"].map(String::from).to_vec();
        let mut inf = ColumnInference::new(&names);
        let rows = [
            ["1", "2026-11-01", "x", ""],
            ["2.25", "2026-11-02 10:00:00", "1", "NULL"],
            ["", "令和8年11月3日", "y", ""],
        ];
        for r in rows {
            inf.add(&r.map(String::from), &o);
        }
        let c = inf.columns();
        assert_eq!(c[0].ty, ColumnType::Decimal);
        assert_eq!((c[0].nulls, c[0].max_scale, c[0].max_precision), (1, 2, 3));
        assert_eq!(c[1].ty, ColumnType::Timestamp);
        assert!(c[1].non_ascii);
        assert_eq!(c[2].ty, ColumnType::String);
        assert_eq!(c[3].ty, ColumnType::Empty);
        assert_eq!(c[3].nulls, 3);
    }
}
