//! [`RecordSource`] for a worksheet: typed rows for the engine.
//!
//! Column types are inferred from the first rows (up to
//! [`ExcelSource::SAMPLE_ROWS`]), which are buffered and then replayed.
//! Numbers become [`Value::Int`] when whole and [`Value::Decimal`] otherwise
//! (from the shortest text that round-trips, as Excel shows it in General
//! format), never [`Value::Float`]. A later row whose value can't be put in
//! its column's type, or with cells to the right of the last header
//! column, is yielded as [`Item::Rejected`], not dropped.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};

use hoppin_core::data::{
    DataError, DataType, Field, Item, Location, Rejected, Row as DataRow, Schema, Value,
};

use crate::cell::format_float;
use crate::{Cell, ExcelError, ExcelOptions, ExcelReader, Row, SheetRef};

/// Which sheets [`ExcelSource::open_sheets`] reads, one after another.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SheetSelection {
    /// Every sheet of the workbook, in order.
    All,
    /// These sheets, in this order.
    List(Vec<SheetRef>),
}

impl std::str::FromStr for SheetSelection {
    type Err = String;

    /// `all`, or sheet names / 1-based positions separated by commas.
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        if s.trim().eq_ignore_ascii_case("all") || s.trim() == "*" {
            return Ok(SheetSelection::All);
        }
        s.split(',')
            .map(|p| p.trim().parse::<SheetRef>())
            .collect::<Result<Vec<_>, _>>()
            .map(SheetSelection::List)
    }
}

/// One or more Excel sheets as a [`RecordSource`](hoppin_core::data::RecordSource).
/// Several sheets must have the same columns; their rows follow each other.
pub struct ExcelSource {
    path: PathBuf,
    options: ExcelOptions,
    reader: ExcelReader,
    /// Sheets to read, and the position of the current one.
    sheets: Vec<String>,
    current: usize,
    headers: Vec<String>,
    schema: Schema,
    /// (sheet position, row)
    buffered: VecDeque<(usize, Row)>,
    file: String,
    /// Name of the added column holding the sheet name.
    sheet_column: Option<String>,
}

impl ExcelSource {
    /// Rows read to infer the column types.
    pub const SAMPLE_ROWS: usize = 1000;

    /// The sheet chosen by `options.sheet` (default: the first).
    pub fn open(path: impl AsRef<Path>, options: ExcelOptions) -> Result<ExcelSource, ExcelError> {
        let reader = ExcelReader::open(path.as_ref(), options.clone())?;
        let sheets = vec![reader.info().sheet.clone()];
        Self::start(path.as_ref(), options, reader, sheets, None)
    }

    /// Several sheets read one after another. With `sheet_column`, a first
    /// column of that name holds each row's sheet name. Sheets with nothing
    /// on them are skipped; a sheet with other columns than the first is an
    /// error.
    pub fn open_sheets(
        path: impl AsRef<Path>,
        options: ExcelOptions,
        selection: &SheetSelection,
        sheet_column: Option<String>,
    ) -> Result<ExcelSource, ExcelError> {
        let path = path.as_ref();
        let first_ref = match selection {
            SheetSelection::All => SheetRef::Index(1),
            SheetSelection::List(l) => l
                .first()
                .cloned()
                .ok_or_else(|| ExcelError::Read("no sheet given".into()))?,
        };
        let reader = ExcelReader::open(
            path,
            ExcelOptions {
                sheet: Some(first_ref),
                ..options.clone()
            },
        )?;
        let all = reader.info().sheets.clone();
        let sheets = match selection {
            SheetSelection::All => all,
            SheetSelection::List(l) => l
                .iter()
                .map(|r| crate::produce::pick_sheet(&all, Some(r)))
                .collect::<Result<_, _>>()?,
        };
        Self::start(path, options, reader, sheets, sheet_column)
    }

    fn start(
        path: &Path,
        options: ExcelOptions,
        reader: ExcelReader,
        sheets: Vec<String>,
        sheet_column: Option<String>,
    ) -> Result<ExcelSource, ExcelError> {
        let headers = reader.headers().to_vec();
        let mut src = ExcelSource {
            path: path.to_path_buf(),
            options,
            reader,
            sheets,
            current: 0,
            headers,
            schema: Schema::new(Vec::new()),
            buffered: VecDeque::new(),
            file: path.display().to_string(),
            sheet_column,
        };
        while src.buffered.len() < Self::SAMPLE_ROWS {
            match src.next_row()? {
                Some(r) => src.buffered.push_back(r),
                None => break,
            }
        }
        let width = src.headers.len();
        let mut kinds: Vec<Option<Kind>> = vec![None; width];
        let mut nullable = vec![false; width];
        for (_, row) in &src.buffered {
            for (i, kind) in kinds.iter_mut().enumerate() {
                match row.cells.get(i).and_then(kind_of) {
                    Some(k) => *kind = Some(kind.map_or(k, |old| old.merge(k))),
                    None => nullable[i] = true,
                }
            }
        }
        let mut fields: Vec<Field> = src
            .sheet_column
            .iter()
            .map(|n| Field::new(n.clone(), DataType::String))
            .collect();
        fields.extend(src.headers.iter().zip(kinds).zip(nullable).map(
            |((name, kind), nullable)| Field {
                nullable: nullable || kind.is_none(),
                ..Field::new(name.clone(), kind.map_or(DataType::String, Kind::data_type))
            },
        ));
        src.schema = Schema::new(fields);
        Ok(src)
    }

    /// The reader of the sheet being read.
    pub fn reader(&self) -> &ExcelReader {
        &self.reader
    }

    /// The sheets this source reads.
    pub fn sheets(&self) -> &[String] {
        &self.sheets
    }

    /// Next row of the current sheet, moving on to the next sheets.
    fn next_row(&mut self) -> Result<Option<(usize, Row)>, ExcelError> {
        loop {
            if let Some(row) = self.reader.next_row()? {
                return Ok(Some((self.current, row)));
            }
            if self.current + 1 >= self.sheets.len() {
                return Ok(None);
            }
            self.current += 1;
            let name = self.sheets[self.current].clone();
            self.reader = ExcelReader::open(
                &self.path,
                ExcelOptions {
                    sheet: Some(SheetRef::Name(name.clone())),
                    ..self.options.clone()
                },
            )?;
            let headers = self.reader.headers();
            if headers.is_empty() {
                continue;
            }
            if self.headers.is_empty() {
                // The sheets so far were empty.
                self.headers = headers.to_vec();
            } else if headers != self.headers.as_slice() {
                return Err(ExcelError::Read(format!(
                    "sheet `{name}` has other columns than `{}`: [{}] vs [{}]; \
                     choose sheets with the same layout",
                    self.sheets[0],
                    headers.join(", "),
                    self.headers.join(", ")
                )));
            }
        }
    }

    fn location(&self, sheet: usize, row: u32) -> Location {
        Location::file(self.file.clone())
            .with_sheet(self.sheets[sheet].clone())
            .with_row(u64::from(row))
    }

    fn convert(&self, sheet: usize, row: Row) -> Item {
        let width = self.headers.len();
        if row.cells.iter().skip(width).any(|c| !c.is_null()) {
            return self.reject(
                sheet,
                &row,
                "cells to the right of the last header column".into(),
            );
        }
        let mut values = Vec::with_capacity(self.schema.len());
        if self.sheet_column.is_some() {
            values.push(Value::Text(self.sheets[sheet].clone()));
        }
        let skip = usize::from(self.sheet_column.is_some());
        for (i, field) in self.schema.fields.iter().skip(skip).enumerate() {
            let cell = row.cells.get(i).unwrap_or(&Cell::Null);
            match to_value(cell, field.ty) {
                Some(v) => values.push(v),
                None => {
                    let reason = format!(
                        "column {}: {} does not fit type {}",
                        field.name,
                        cell.to_text(),
                        field.ty
                    );
                    return self.reject(sheet, &row, reason);
                }
            }
        }
        Item::Row(DataRow {
            row: u64::from(row.row),
            values,
        })
    }

    fn reject(&self, sheet: usize, row: &Row, reason: String) -> Item {
        Item::Rejected(Rejected {
            location: self.location(sheet, row.row),
            reason,
            raw: row.cells.iter().map(Cell::to_text).collect(),
        })
    }
}

impl hoppin_core::data::RecordSource for ExcelSource {
    fn schema(&self) -> &Schema {
        &self.schema
    }

    fn next_item(&mut self) -> Result<Option<Item>, DataError> {
        let (sheet, row) = match self.buffered.pop_front() {
            Some(r) => r,
            None => match self.next_row() {
                Ok(Some(r)) => r,
                Ok(None) => return Ok(None),
                Err(e) => {
                    return Err(DataError::new(
                        Location::file(self.file.clone())
                            .with_sheet(self.sheets[self.current].clone()),
                        e.to_string(),
                    ));
                }
            },
        };
        Ok(Some(self.convert(sheet, row)))
    }

    fn name(&self) -> String {
        if self.sheets.len() == 1 {
            format!("{} [{}]", self.file, self.sheets[0])
        } else {
            format!("{} [{} sheets]", self.file, self.sheets.len())
        }
    }
}

/// Column type while sampling.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Kind {
    Bool,
    Int { int_digits: u8 },
    Decimal { int_digits: u8, scale: u8 },
    Date,
    Timestamp,
    Text,
}

impl Kind {
    fn merge(self, other: Kind) -> Kind {
        use Kind::*;
        match (self, other) {
            (a, b) if a == b => a,
            (Int { int_digits: a }, Int { int_digits: b }) => Int {
                int_digits: a.max(b),
            },
            (Int { int_digits }, Decimal { .. }) | (Decimal { .. }, Int { int_digits }) => {
                Decimal {
                    int_digits,
                    scale: 0,
                }
                .merge(if matches!(self, Decimal { .. }) {
                    self
                } else {
                    other
                })
            }
            (
                Decimal {
                    int_digits: a,
                    scale: s,
                },
                Decimal {
                    int_digits: b,
                    scale: t,
                },
            ) => Decimal {
                int_digits: a.max(b),
                scale: s.max(t),
            },
            (Date, Timestamp) | (Timestamp, Date) => Timestamp,
            _ => Text,
        }
    }

    fn data_type(self) -> DataType {
        match self {
            Kind::Bool => DataType::Boolean,
            Kind::Int { .. } => DataType::Integer,
            Kind::Decimal { int_digits, scale } => DataType::Decimal {
                precision: (int_digits.saturating_add(scale)).clamp(1, 38),
                scale: scale.min(37),
            },
            Kind::Date => DataType::Date,
            Kind::Timestamp => DataType::Timestamp,
            Kind::Text => DataType::String,
        }
    }
}

fn kind_of(cell: &Cell) -> Option<Kind> {
    Some(match cell {
        Cell::Null | Cell::Error(_) => return None,
        Cell::Bool(_) => Kind::Bool,
        Cell::Int(i) => int_kind(*i),
        Cell::Float(f) => match number(*f) {
            Value::Int(i) => int_kind(i),
            Value::Decimal(s) => {
                let d = s.trim_start_matches('-');
                let (int, frac) = d.split_once('.').unwrap_or((d, ""));
                Kind::Decimal {
                    int_digits: int.trim_start_matches('0').len().min(38) as u8,
                    scale: frac.len().min(37) as u8,
                }
            }
            _ => Kind::Text,
        },
        Cell::Text(_) => Kind::Text,
        Cell::Date(_) => Kind::Date,
        Cell::Timestamp(_) => Kind::Timestamp,
    })
}

fn int_kind(i: i64) -> Kind {
    Kind::Int {
        int_digits: i.unsigned_abs().to_string().trim_start_matches('0').len() as u8,
    }
}

/// A spreadsheet number: whole numbers in the i64 range as `Int`, others as
/// an exact `Decimal` of their General-format text; NaN or infinity as text.
fn number(f: f64) -> Value {
    if f.fract() == 0.0 && f.abs() < 9.0e15 {
        return Value::Int(f as i64);
    }
    let text = format_float(f);
    Value::decimal(&text).unwrap_or(Value::Text(text))
}

/// The value of `cell` in a column of type `ty`, or `None` if it doesn't fit.
fn to_value(cell: &Cell, ty: DataType) -> Option<Value> {
    let v = match cell {
        Cell::Null | Cell::Error(_) => return Some(Value::Null),
        Cell::Bool(b) => Value::Bool(*b),
        Cell::Int(i) => Value::Int(*i),
        Cell::Float(f) => number(*f),
        Cell::Text(s) => Value::Text(s.clone()),
        Cell::Date(d) => Value::Date(*d),
        Cell::Timestamp(t) => Value::Timestamp(*t),
    };
    match (ty, v) {
        (DataType::String, Value::Text(s)) => Some(Value::Text(s)),
        (DataType::String, _) => Some(Value::Text(cell.to_text())),
        (DataType::Boolean, v @ Value::Bool(_)) => Some(v),
        (DataType::Integer, v @ Value::Int(_)) => Some(v),
        (DataType::Decimal { .. }, Value::Int(i)) => Some(Value::Decimal(i.to_string())),
        (DataType::Decimal { .. }, v @ Value::Decimal(_)) => Some(v),
        (DataType::Date, v @ Value::Date(_)) => Some(v),
        (DataType::Timestamp, v @ Value::Timestamp(_)) => Some(v),
        (DataType::Timestamp, Value::Date(d)) => {
            Some(Value::Timestamp(hoppin_core::date::Timestamp {
                date: d,
                hour: 0,
                minute: 0,
                second: 0,
                nanos: 0,
            }))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers() {
        assert_eq!(number(3.0), Value::Int(3));
        assert_eq!(number(1000.5), Value::Decimal("1000.5".into()));
        assert_eq!(number(0.1 + 0.2), Value::Decimal("0.3".into()));
        assert_eq!(number(-2.25), Value::Decimal("-2.25".into()));
    }

    #[test]
    fn kinds_widen() {
        let d = Kind::Decimal {
            int_digits: 4,
            scale: 1,
        };
        let i = Kind::Int { int_digits: 5 };
        assert_eq!(
            i.merge(d),
            Kind::Decimal {
                int_digits: 5,
                scale: 1
            }
        );
        assert_eq!(d.merge(Kind::Int { int_digits: 2 }), d);
        assert_eq!(Kind::Date.merge(Kind::Timestamp), Kind::Timestamp);
        assert_eq!(i.merge(Kind::Text), Kind::Text);
        assert_eq!(
            d.data_type(),
            DataType::Decimal {
                precision: 5,
                scale: 1
            }
        );
    }

    #[test]
    fn values_fit_or_not() {
        assert_eq!(
            to_value(
                &Cell::Int(5),
                DataType::Decimal {
                    precision: 3,
                    scale: 1
                }
            ),
            Some(Value::Decimal("5".into()))
        );
        assert_eq!(to_value(&Cell::Text("x".into()), DataType::Integer), None);
        assert_eq!(
            to_value(&Cell::Float(2.0), DataType::String),
            Some(Value::Text("2".into()))
        );
    }
}
