//! `.xlsx` output: a [`RecordSink`] that writes one worksheet with
//! [elixcee](https://crates.io/crates/elixcee)'s streaming writer, so memory
//! stays flat however many rows are written. The file is written beside its
//! target and renamed into place only when [`RecordSink::finish`] succeeds.
//!
//! The first row holds the column names. Integers, floats and booleans are
//! numbers and booleans; exact decimals are numbers when a double holds them
//! exactly as written (up to 15 significant digits), otherwise text, so no
//! digit is lost. Dates and timestamps are written as ISO text
//! (`2026-11-01`, `2026-11-01 09:30:00`) until the streaming writer can
//! style date cells (kent-tokyo/elixcee#119, #120).

use std::path::{Path, PathBuf};

use elixcee::stream_writer::XlsxStreamWriter;
use elixcee::types::Variant;
use hoppin_core::data::{DataError, Location, RecordSink, Row, Schema, Value};

/// Excel's limits.
const MAX_ROWS: u64 = 1_048_576;
const MAX_COLUMNS: usize = 16_384;
const MAX_TEXT: usize = 32_767;

/// Writes rows to an `.xlsx` file.
pub struct XlsxSink {
    path: PathBuf,
    writer: Option<XlsxStreamWriter>,
    rows: u64,
    cells: Vec<Variant>,
}

impl XlsxSink {
    pub fn create(path: impl AsRef<Path>) -> Result<XlsxSink, DataError> {
        let path = path.as_ref().to_path_buf();
        let target = path.to_str().ok_or_else(|| {
            DataError::new(
                Location::file(path.display().to_string()),
                "path is not UTF-8",
            )
        })?;
        let writer = XlsxStreamWriter::create(target).map_err(|e| err(&path, e))?;
        Ok(XlsxSink {
            path,
            writer: Some(writer),
            rows: 0,
            cells: Vec::new(),
        })
    }

    fn writer(&mut self) -> Result<&mut XlsxStreamWriter, DataError> {
        let path = self.path.clone();
        self.writer
            .as_mut()
            .ok_or_else(|| err(&path, "the output is already finished"))
    }
}

fn err(path: &Path, e: impl std::fmt::Display) -> DataError {
    DataError::new(Location::file(path.display().to_string()), e.to_string())
}

/// A decimal as a double, when the double shows the same digits.
fn exact_number(s: &str) -> Option<f64> {
    let digits = s.bytes().filter(u8::is_ascii_digit).count();
    let significant = s
        .trim_start_matches('-')
        .trim_start_matches(['0', '.'])
        .bytes()
        .filter(u8::is_ascii_digit)
        .count();
    if digits == 0 || significant > 15 {
        return None;
    }
    s.parse::<f64>().ok().filter(|f| f.is_finite())
}

/// The cell for a value, or why it can't be written.
fn variant(v: &Value) -> Result<Variant, String> {
    Ok(match v {
        Value::Null => Variant::Empty,
        Value::Bool(b) => Variant::Boolean(*b),
        Value::Int(i) => Variant::Integer(*i),
        Value::Float(f) if f.is_finite() => Variant::Float(*f),
        Value::Float(f) => return Err(format!("{f} can't be stored in Excel")),
        Value::Decimal(s) => match exact_number(s) {
            Some(f) => Variant::Float(f),
            None => Variant::Str(s.clone()),
        },
        Value::Text(s) if s.chars().count() > MAX_TEXT => {
            return Err(format!("text longer than Excel's {MAX_TEXT} characters"));
        }
        Value::Text(s) => Variant::Str(s.clone()),
        Value::Date(_) | Value::Timestamp(_) => Variant::Str(v.to_string()),
    })
}

impl RecordSink for XlsxSink {
    fn begin(&mut self, schema: &Schema) -> Result<(), DataError> {
        if schema.len() > MAX_COLUMNS {
            return Err(err(
                &self.path,
                format!(
                    "{} columns; an Excel sheet holds at most {MAX_COLUMNS}",
                    schema.len()
                ),
            ));
        }
        let header: Vec<Variant> = schema
            .names()
            .map(|n| Variant::Str(n.to_string()))
            .collect();
        let path = self.path.clone();
        self.writer()?
            .append_row(&header)
            .map_err(|e| err(&path, e))?;
        self.rows = 1;
        Ok(())
    }

    fn write(&mut self, row: &Row) -> Result<Option<String>, DataError> {
        if self.rows >= MAX_ROWS {
            return Err(err(
                &self.path,
                format!("an Excel sheet holds at most {MAX_ROWS} rows (header included)"),
            ));
        }
        let mut cells = std::mem::take(&mut self.cells);
        cells.clear();
        for v in &row.values {
            match variant(v) {
                Ok(c) => cells.push(c),
                Err(reason) => {
                    self.cells = cells;
                    return Ok(Some(reason));
                }
            }
        }
        let path = self.path.clone();
        let result = self.writer()?.append_row(&cells).map_err(|e| err(&path, e));
        self.cells = cells;
        result?;
        self.rows += 1;
        Ok(None)
    }

    fn finish(&mut self) -> Result<(), DataError> {
        match self.writer.take() {
            Some(w) => w.finish().map_err(|e| err(&self.path, e)),
            None => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decimals_stay_exact() {
        assert_eq!(exact_number("1650.5"), Some(1650.5));
        assert_eq!(exact_number("-0.000123"), Some(-0.000123));
        assert_eq!(exact_number("1234567890.12345"), Some(1234567890.12345));
        assert_eq!(exact_number("12345678901234567"), None);
        assert_eq!(
            variant(&Value::Decimal("0.1234567890123456789".into())),
            Ok(Variant::Str("0.1234567890123456789".into()))
        );
    }
}
