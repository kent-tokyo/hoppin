//! Record model shared by every reader, transform and writer.
//!
//! Readers (CSV, Excel, ...) implement [`RecordSource`]; writers (CSV,
//! Snowflake stage, ...) implement [`RecordSink`]; `hoppin-engine` connects
//! them. Numbers that must stay exact (money) are [`Value::Decimal`], kept as
//! their digits and never converted to floating point.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::date::{Date, Timestamp};

/// Column type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum DataType {
    Boolean,
    /// 64-bit signed integer.
    Integer,
    /// Exact decimal: `precision` significant digits, `scale` after the point.
    Decimal {
        precision: u8,
        scale: u8,
    },
    /// Binary floating point (only for sources that store floats).
    Float,
    String,
    Date,
    /// Date and time without time zone.
    Timestamp,
}

impl fmt::Display for DataType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DataType::Boolean => f.write_str("boolean"),
            DataType::Integer => f.write_str("integer"),
            DataType::Decimal { precision, scale } => write!(f, "decimal({precision},{scale})"),
            DataType::Float => f.write_str("float"),
            DataType::String => f.write_str("string"),
            DataType::Date => f.write_str("date"),
            DataType::Timestamp => f.write_str("timestamp"),
        }
    }
}

/// One value.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Null,
    Bool(bool),
    Int(i64),
    /// Exact decimal as text: optional `-`, digits, optional `.` and digits
    /// (`"-123.45"`). Use [`Value::decimal`] to build one.
    Decimal(String),
    Float(f64),
    Text(String),
    Date(Date),
    Timestamp(Timestamp),
}

impl Value {
    /// A [`Value::Decimal`] from text, or `None` if it is not a plain
    /// decimal number (no exponent, no thousands separators).
    pub fn decimal(s: &str) -> Option<Value> {
        let digits = s.strip_prefix(['-', '+']).unwrap_or(s);
        let (int, frac) = digits.split_once('.').unwrap_or((digits, ""));
        let ok = !int.is_empty()
            && int.bytes().all(|b| b.is_ascii_digit())
            && frac.bytes().all(|b| b.is_ascii_digit())
            && !(digits.contains('.') && frac.is_empty());
        ok.then(|| Value::Decimal(s.strip_prefix('+').unwrap_or(s).to_string()))
    }

    pub fn is_null(&self) -> bool {
        matches!(self, Value::Null)
    }

    /// The natural type of this value (`None` for NULL).
    pub fn data_type(&self) -> Option<DataType> {
        Some(match self {
            Value::Null => return None,
            Value::Bool(_) => DataType::Boolean,
            Value::Int(_) => DataType::Integer,
            Value::Decimal(s) => {
                let d = s.trim_start_matches('-');
                let (int, frac) = d.split_once('.').unwrap_or((d, ""));
                let int_digits = int.trim_start_matches('0').len();
                DataType::Decimal {
                    precision: (int_digits + frac.len()).clamp(1, 38) as u8,
                    scale: frac.len().min(37) as u8,
                }
            }
            Value::Float(_) => DataType::Float,
            Value::Text(_) => DataType::String,
            Value::Date(_) => DataType::Date,
            Value::Timestamp(_) => DataType::Timestamp,
        })
    }
}

impl fmt::Display for Value {
    /// Text form used by CSV output: NULL is empty, dates are ISO 8601.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Value::Null => Ok(()),
            Value::Bool(b) => write!(f, "{b}"),
            Value::Int(i) => write!(f, "{i}"),
            Value::Decimal(s) | Value::Text(s) => f.write_str(s),
            Value::Float(x) => write!(f, "{x}"),
            Value::Date(d) => write!(f, "{d}"),
            Value::Timestamp(t) => write!(f, "{t}"),
        }
    }
}

/// A column.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Field {
    pub name: String,
    #[serde(flatten)]
    pub ty: DataType,
    pub nullable: bool,
}

impl Field {
    pub fn new(name: impl Into<String>, ty: DataType) -> Field {
        Field {
            name: name.into(),
            ty,
            nullable: true,
        }
    }
}

/// Column list of a record stream.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Schema {
    pub fields: Vec<Field>,
}

impl Schema {
    pub fn new(fields: Vec<Field>) -> Schema {
        Schema { fields }
    }

    pub fn len(&self) -> usize {
        self.fields.len()
    }

    pub fn is_empty(&self) -> bool {
        self.fields.is_empty()
    }

    /// Index of the column named `name` (exact match).
    pub fn index_of(&self, name: &str) -> Option<usize> {
        self.fields.iter().position(|f| f.name == name)
    }

    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.fields.iter().map(|f| f.name.as_str())
    }
}

/// Where a row came from, for error messages: file, sheet and 1-based
/// line (text files) or row (spreadsheets).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Location {
    pub file: Option<String>,
    pub sheet: Option<String>,
    pub row: Option<u64>,
    pub column: Option<String>,
}

impl Location {
    pub fn file(file: impl Into<String>) -> Location {
        Location {
            file: Some(file.into()),
            ..Location::default()
        }
    }

    pub fn with_row(mut self, row: u64) -> Location {
        self.row = Some(row);
        self
    }

    pub fn with_sheet(mut self, sheet: impl Into<String>) -> Location {
        self.sheet = Some(sheet.into());
        self
    }

    pub fn with_column(mut self, column: impl Into<String>) -> Location {
        self.column = Some(column.into());
        self
    }
}

impl fmt::Display for Location {
    /// `売上.xlsx, sheet 明細, row 12, column 金額`
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut parts = Vec::new();
        if let Some(x) = &self.file {
            parts.push(x.clone());
        }
        if let Some(x) = &self.sheet {
            parts.push(format!("sheet {x}"));
        }
        if let Some(x) = self.row {
            parts.push(format!("row {x}"));
        }
        if let Some(x) = &self.column {
            parts.push(format!("column {x}"));
        }
        f.write_str(&parts.join(", "))
    }
}

/// A record.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    /// 1-based line (text) or row (spreadsheet) in the source.
    pub row: u64,
    pub values: Vec<Value>,
}

/// A row that a reader or transform could not accept. Rejected rows are
/// counted and kept (reject file, load history), never silently dropped.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rejected {
    pub location: Location,
    pub reason: String,
    /// The raw field texts, as far as they could be read.
    pub raw: Vec<String>,
}

/// What a reader yields.
#[derive(Debug, Clone, PartialEq)]
pub enum Item {
    Row(Row),
    Rejected(Rejected),
}

/// An error that stops the run (I/O, unreadable file, ...).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DataError {
    pub location: Location,
    pub message: String,
}

impl DataError {
    pub fn new(location: Location, message: impl Into<String>) -> DataError {
        DataError {
            location,
            message: message.into(),
        }
    }
}

impl fmt::Display for DataError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let loc = self.location.to_string();
        if loc.is_empty() {
            f.write_str(&self.message)
        } else {
            write!(f, "{loc}: {}", self.message)
        }
    }
}

impl std::error::Error for DataError {}

/// A reader: CSV file, Excel sheet, ...
pub trait RecordSource {
    /// Columns of every row this source yields.
    fn schema(&self) -> &Schema;

    /// The next row or rejected row; `Ok(None)` at the end.
    fn next_item(&mut self) -> Result<Option<Item>, DataError>;

    /// Name used in messages (usually the file name).
    fn name(&self) -> String;
}

/// A writer: CSV file, Snowflake stage, ...
pub trait RecordSink {
    /// Called once before the first row with the final schema.
    fn begin(&mut self, schema: &Schema) -> Result<(), DataError>;

    /// Writes a row. `Ok(Some(reason))` rejects the row (e.g. a character
    /// the output encoding cannot hold) without stopping the run.
    fn write(&mut self, row: &Row) -> Result<Option<String>, DataError>;

    /// Flushes and closes the output.
    fn finish(&mut self) -> Result<(), DataError>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decimals_stay_exact() {
        let v = Value::decimal("-0012345.6700").unwrap();
        assert_eq!(v.to_string(), "-0012345.6700");
        assert_eq!(
            v.data_type(),
            Some(DataType::Decimal {
                precision: 9,
                scale: 4
            })
        );
        assert_eq!(Value::decimal("+1.5"), Some(Value::Decimal("1.5".into())));
        for bad in ["1e5", "1,000", "1.", ".5", "", "-", "１２"] {
            assert_eq!(Value::decimal(bad), None, "{bad}");
        }
    }

    #[test]
    fn display() {
        assert_eq!(Value::Null.to_string(), "");
        assert_eq!(
            Value::Date(Date::new(2026, 11, 4).unwrap()).to_string(),
            "2026-11-04"
        );
        assert_eq!(Value::Text("売上".into()).to_string(), "売上");
        assert_eq!(
            DataType::Decimal {
                precision: 12,
                scale: 2
            }
            .to_string(),
            "decimal(12,2)"
        );
    }

    #[test]
    fn location_and_error() {
        let loc = Location::file("売上_202611.xlsx")
            .with_sheet("明細")
            .with_row(12)
            .with_column("金額");
        assert_eq!(
            loc.to_string(),
            "売上_202611.xlsx, sheet 明細, row 12, column 金額"
        );
        let e = DataError::new(loc, "not a number");
        assert!(e.to_string().ends_with("column 金額: not a number"));
        assert_eq!(DataError::new(Location::default(), "x").to_string(), "x");
    }

    #[test]
    fn schema_lookup() {
        let s = Schema::new(vec![
            Field::new("年月", DataType::String),
            Field::new(
                "金額",
                DataType::Decimal {
                    precision: 12,
                    scale: 0,
                },
            ),
        ]);
        assert_eq!(s.index_of("金額"), Some(1));
        assert_eq!(s.names().collect::<Vec<_>>(), ["年月", "金額"]);
        let json = serde_json::to_string(&s.fields[1]).unwrap();
        assert_eq!(
            json,
            r#"{"name":"金額","type":"decimal","precision":12,"scale":0,"nullable":true}"#
        );
    }
}
