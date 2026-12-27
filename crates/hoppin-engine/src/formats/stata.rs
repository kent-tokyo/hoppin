//! Stata data sets (`.dta`), read only. Values are the stored codes (not
//! their value labels); Stata's missing values (`.`, `.a` to `.z`) are null.

use std::fs::File;
use std::io::BufReader;
use std::path::Path;

use dta::stata::dta::dta_reader::DtaReader;
use dta::stata::dta::long_string_table::LongStringTable;
use dta::stata::dta::record_reader::RecordReader;
use dta::stata::dta::value::Value as Cell;
use dta::stata::dta::variable_type::VariableType;
use dta::stata::stata_byte::StataByte;
use dta::stata::stata_double::StataDouble;
use dta::stata::stata_float::StataFloat;
use dta::stata::stata_int::StataInt;
use dta::stata::stata_long::StataLong;
use hoppin_core::data::{
    DataError, DataType, Field, Item, Location, RecordSource, Row, Schema, Value,
};

use super::stats::{date, timestamp, whole};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadOptions {
    pub columns: Vec<String>,
    /// For files older than Stata 14, which do not say their encoding.
    pub encoding: Option<String>,
}

/// Days from 1960-01-01, the Stata epoch, to 1970-01-01.
const EPOCH_DAYS: i64 = 3653;

/// What a number means, from its display format.
#[derive(Clone, Copy, PartialEq)]
enum Period {
    None,
    Day,
    Millisecond,
    Week,
    Month,
    Quarter,
    Half,
    Year,
}

fn period(format: &str) -> Period {
    let Some(rest) = format.strip_prefix('%') else {
        return Period::None;
    };
    let rest = rest.trim_start_matches('-');
    if rest.starts_with('d') {
        return Period::Day;
    }
    match rest.get(..2) {
        Some("td") => Period::Day,
        Some("tc") => Period::Millisecond,
        Some("tw") => Period::Week,
        Some("tm") => Period::Month,
        Some("tq") => Period::Quarter,
        Some("th") => Period::Half,
        Some("ty") => Period::Year,
        // `%tC` counts leap seconds; the number is kept as it is.
        _ => Period::None,
    }
}

pub struct Source {
    name: String,
    reader: RecordReader<BufReader<File>>,
    strings: LongStringTable,
    picked: Vec<usize>,
    periods: Vec<Period>,
    schema: Schema,
    encoding: &'static encoding_rs::Encoding,
    rows: u64,
    n: u64,
}

fn bad(what: impl std::fmt::Display) -> String {
    format!("not a readable Stata data set: {what}")
}

impl Source {
    pub fn open(path: &Path, opts: &ReadOptions) -> Result<Source, String> {
        let mut reader = DtaReader::new();
        if let Some(label) = &opts.encoding {
            let label = label.to_ascii_lowercase();
            let label = label
                .replace("cp932", "shift_jis")
                .replace("cp125", "windows-125");
            reader = reader.encoding(
                encoding_rs::Encoding::for_label(label.as_bytes())
                    .ok_or_else(|| format!("unknown `encoding` `{label}`"))?,
            );
        }
        let mut characteristics = reader
            .from_path(path)
            .map_err(bad)?
            .read_header()
            .map_err(bad)?
            .read_schema()
            .map_err(bad)?;
        characteristics.skip_to_end().map_err(bad)?;
        let mut records = characteristics.into_record_reader().map_err(bad)?;
        let rows = records.header().observation_count();
        let encoding = records.encoding();
        let variables = records.schema().variables().to_vec();
        let mut strings = LongStringTable::for_reading();
        // Long strings are kept after the rows.
        if variables
            .iter()
            .any(|v| v.variable_type() == VariableType::LongString)
        {
            let mut long = records.seek_long_strings().map_err(bad)?;
            long.read_remaining_into(&mut strings).map_err(bad)?;
            records = long.seek_records().map_err(bad)?;
        }
        let names: Vec<String> = variables.iter().map(|v| v.name().to_string()).collect();
        let picked = super::pick(&names, &opts.columns)?;
        let periods: Vec<Period> = variables.iter().map(|v| period(v.format())).collect();
        let schema = Schema::new(
            picked
                .iter()
                .map(|&i| {
                    let ty = match (variables[i].variable_type(), periods[i]) {
                        (VariableType::FixedString(_) | VariableType::LongString, _) => {
                            DataType::String
                        }
                        (_, Period::Millisecond) => DataType::Timestamp,
                        (_, Period::None) => match variables[i].variable_type() {
                            VariableType::Float | VariableType::Double => DataType::Float,
                            _ => DataType::Integer,
                        },
                        _ => DataType::Date,
                    };
                    Field::new(names[i].clone(), ty)
                })
                .collect(),
        );
        Ok(Source {
            name: super::file_name(path),
            reader: records,
            strings,
            picked,
            periods,
            schema,
            encoding,
            rows,
            n: 0,
        })
    }
}

enum Number {
    Int(i64),
    Float(f64),
}

fn value(number: Number, period: Period) -> Result<Value, String> {
    if period == Period::None {
        return Ok(match number {
            Number::Int(i) => Value::Int(i),
            Number::Float(f) => Value::Float(f),
        });
    }
    let n = match number {
        Number::Int(i) => i,
        Number::Float(f) if f.fract() == 0.0 => whole(f)?,
        Number::Float(_) => return Err("a date that is not a whole number".into()),
    };
    // The first day of a week, month, quarter, half or year.
    let month = |months: i64| {
        let year = 1960 + months.div_euclid(12);
        u16::try_from(year)
            .ok()
            .and_then(|y| hoppin_core::date::Date::new(y, months.rem_euclid(12) as u8 + 1, 1))
            .map(Value::Date)
            .ok_or_else(|| "a date out of range".to_string())
    };
    let times = |by: i64| {
        n.checked_mul(by)
            .ok_or_else(|| "a date out of range".to_string())
    };
    match period {
        Period::Day => Ok(Value::Date(date(n - EPOCH_DAYS)?)),
        Period::Millisecond => timestamp(times(1000)? - EPOCH_DAYS * 86_400_000_000),
        // Weeks count 52 to a year; the last one takes the days left over.
        Period::Week => {
            let year = i32::try_from(1960 + n.div_euclid(52)).ok();
            let new_year = year
                .and_then(|y| chrono::NaiveDate::from_ymd_opt(y, 1, 1))
                .ok_or("a date out of range")?;
            let days = new_year
                .signed_duration_since(chrono::NaiveDate::default())
                .num_days();
            Ok(Value::Date(date(days + n.rem_euclid(52) * 7)?))
        }
        Period::Month => month(n),
        Period::Quarter => month(times(3)?),
        Period::Half => month(times(6)?),
        Period::Year => month(times(12)? - 1960 * 12),
        Period::None => unreachable!("handled above"),
    }
}

impl RecordSource for Source {
    fn schema(&self) -> &Schema {
        &self.schema
    }

    fn next_item(&mut self) -> Result<Option<Item>, DataError> {
        let row = self.n + 1;
        let fail = |e: String| DataError::new(Location::file(&self.name).with_row(row), e);
        let Some(record) = self.reader.read_record().map_err(|e| fail(e.to_string()))? else {
            if self.n < self.rows {
                return Err(fail(format!(
                    "the file says it has {} rows but only {} could be read; it may be cut off",
                    self.rows, self.n
                )));
            }
            return Ok(None);
        };
        let cells = record.values();
        let mut values = Vec::with_capacity(self.picked.len());
        for &i in &self.picked {
            let period = self.periods[i];
            let value = match &cells[i] {
                Cell::Byte(StataByte::Present(x)) => value(Number::Int((*x).into()), period),
                Cell::Int(StataInt::Present(x)) => value(Number::Int((*x).into()), period),
                Cell::Long(StataLong::Present(x)) => value(Number::Int((*x).into()), period),
                // The shortest digits of the 4-byte number, so 0.1 stays 0.1.
                Cell::Float(StataFloat::Present(x)) => value(
                    Number::Float(x.to_string().parse().unwrap_or(f64::NAN)),
                    period,
                ),
                Cell::Double(StataDouble::Present(x)) => value(Number::Float(*x), period),
                Cell::Byte(_) | Cell::Int(_) | Cell::Long(_) | Cell::Float(_) | Cell::Double(_) => {
                    Ok(Value::Null)
                }
                Cell::String(s) if s.is_empty() => Ok(Value::Null),
                Cell::String(s) => Ok(Value::Text(s.to_string())),
                Cell::LongStringRef(r) => match self.strings.get(r) {
                    Some(long) => long
                        .data_str(self.encoding)
                        .map(|s| Value::Text(s.trim_end_matches('\0').to_string()))
                        .ok_or_else(|| "a long string that is not text".to_string()),
                    // An empty long string has no entry.
                    None => Ok(Value::Null),
                },
            };
            values.push(value.map_err(|e| {
                DataError::new(
                    Location::file(&self.name)
                        .with_row(row)
                        .with_column(&self.schema.fields[values.len()].name),
                    e,
                )
            })?);
        }
        self.n = row;
        Ok(Some(Item::Row(Row { row, values })))
    }

    fn name(&self) -> String {
        self.name.clone()
    }
}
