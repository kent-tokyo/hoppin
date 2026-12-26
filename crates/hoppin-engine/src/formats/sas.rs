//! SAS data sets (`.sas7bdat`), read only.

use std::ops::ControlFlow;
use std::path::Path;
use std::sync::mpsc::{Receiver, sync_channel};

use hoppin_core::data::{
    DataError, DataType, Field, Item, Location, RecordSource, Row, Schema, Value,
};
use hoppin_core::date::{Date, Timestamp};
use sas7bdat::{
    CellValue, Dataset, LogicalType, OpenOptions, SasDateTime, StringDecodeOptions,
    Utf8ValidationMode,
};

/// Rows handed over at a time.
const BATCH: usize = 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadOptions {
    pub columns: Vec<String>,
    /// Overrides the encoding the file declares.
    pub encoding: Option<String>,
}

type Batch = Result<Vec<Vec<Value>>, String>;

pub struct Source {
    name: String,
    schema: Schema,
    batches: Receiver<Batch>,
    batch: std::vec::IntoIter<Vec<Value>>,
    n: u64,
}

fn date(unix_days: i32) -> Result<Date, String> {
    chrono::DateTime::from_timestamp(i64::from(unix_days) * 86_400, 0)
        .and_then(|t| {
            use chrono::Datelike;
            let d = t.date_naive();
            Date::new(
                u16::try_from(d.year()).ok()?,
                d.month() as u8,
                d.day() as u8,
            )
        })
        .ok_or_else(|| "a date out of range".to_string())
}

fn timestamp(unix_seconds: i64, micros: u32) -> Result<Value, String> {
    use chrono::{Datelike, Timelike};
    let t = chrono::DateTime::from_timestamp(unix_seconds, 0)
        .ok_or("a date and time out of range")?
        .naive_utc();
    let d = t.date();
    Ok(Value::Timestamp(Timestamp {
        date: u16::try_from(d.year())
            .ok()
            .and_then(|y| Date::new(y, d.month() as u8, d.day() as u8))
            .ok_or("a date and time out of range")?,
        hour: t.hour() as u8,
        minute: t.minute() as u8,
        second: t.second() as u8,
        nanos: micros * 1000,
    }))
}

fn time(seconds: i64, micros: u32) -> String {
    let s = seconds.unsigned_abs();
    let sign = if seconds < 0 { "-" } else { "" };
    let fraction = if micros == 0 {
        String::new()
    } else {
        format!(".{micros:06}")
    };
    format!(
        "{sign}{:02}:{:02}:{:02}{fraction}",
        s / 3600,
        s / 60 % 60,
        s % 60
    )
}

/// Seconds and microseconds of a number with a fraction, which the reader
/// hands over as a plain number.
fn split(x: f64) -> (i64, u32) {
    let micros = (x * 1e6).round() as i128;
    (
        micros.div_euclid(1_000_000) as i64,
        micros.rem_euclid(1_000_000) as u32,
    )
}

fn value(cell: &CellValue<'_>, kind: LogicalType) -> Result<Value, String> {
    Ok(match cell {
        CellValue::Null => Value::Null,
        CellValue::Int32(i) => Value::Int((*i).into()),
        CellValue::Int64(i) => Value::Int(*i),
        CellValue::Float64(x) if x.is_nan() => Value::Null,
        CellValue::Float64(x) if kind == LogicalType::DateTime => {
            let (s, micros) = split(*x);
            timestamp(s - SasDateTime::SECONDS_SAS_TO_UNIX, micros)?
        }
        CellValue::Float64(x) if kind == LogicalType::Time && *x >= 0.0 => {
            let (s, micros) = split(*x);
            Value::Text(time(s, micros))
        }
        CellValue::Float64(x) => Value::Float(*x),
        CellValue::Str(s) if s.is_empty() => Value::Null,
        CellValue::Str(s) => Value::Text((*s).to_string()),
        CellValue::Bytes(b) => Value::Text(b.iter().map(|x| format!("{x:02x}")).collect()),
        CellValue::Date(d) => Value::Date(date(d.unix_days())?),
        CellValue::DateTime(t) => timestamp(t.unix_seconds(), 0)?,
        CellValue::Time(t) => Value::Text(time(t.seconds_since_midnight.into(), 0)),
    })
}

impl Source {
    pub fn open(path: &Path, opts: &ReadOptions) -> Result<Source, String> {
        let bad = |e| format!("not a readable SAS data set: {e}");
        let mut options = OpenOptions::builder();
        if let Some(e) = &opts.encoding {
            options = options
                .encoding(e)
                .map_err(|x| format!("`encoding`: {x}"))?;
        }
        let dataset = Dataset::open_with(path, options.build()).map_err(bad)?;
        let names: Vec<String> = dataset.columns().iter().map(|c| c.name.clone()).collect();
        let picked = super::pick(&names, &opts.columns)?;
        let fields = picked
            .iter()
            .map(|&i| {
                let ty = match dataset.columns()[i].logical_type {
                    LogicalType::Integer => DataType::Integer,
                    LogicalType::Float => DataType::Float,
                    LogicalType::Date => DataType::Date,
                    LogicalType::DateTime => DataType::Timestamp,
                    LogicalType::String | LogicalType::Time | LogicalType::Bytes => {
                        DataType::String
                    }
                };
                Field::new(names[i].clone(), ty)
            })
            .collect();
        let kinds: Vec<LogicalType> = dataset.columns().iter().map(|c| c.logical_type).collect();
        let meta = dataset.metadata();
        let expected = meta.row_count.saturating_sub(meta.deleted_row_count);
        let (send, batches) = sync_channel::<Batch>(2);
        std::thread::spawn(move || {
            let strings = StringDecodeOptions::builder()
                .utf8_validation(Utf8ValidationMode::Strict)
                .build();
            let mut rows = Vec::with_capacity(BATCH);
            let mut count = 0_u64;
            let mut failed = None;
            let scan = dataset
                .scan()
                .with_string_options(strings)
                .visit_rows(|row| {
                    let mut values = Vec::with_capacity(picked.len());
                    for &i in &picked {
                        let cell = row.get(i).unwrap_or(&CellValue::Null);
                        match value(cell, kinds[i]) {
                            Ok(v) => values.push(v),
                            Err(e) => {
                                failed = Some(format!("column `{}`: {e}", names[i]));
                                return Ok(ControlFlow::Break(()));
                            }
                        }
                    }
                    rows.push(values);
                    count += 1;
                    // The reader stopped listening: stop reading.
                    if rows.len() == BATCH && send.send(Ok(std::mem::take(&mut rows))).is_err() {
                        return Ok(ControlFlow::Break(()));
                    }
                    Ok(ControlFlow::Continue(()))
                });
            let error = match (scan, failed) {
                (_, Some(e)) => Some(e),
                (Err(e), None) => Some(e.to_string()),
                (Ok(_), None) if count < expected => Some(format!(
                    "the file says it has {expected} rows but only {count} could be read; it may be cut off"
                )),
                _ => None,
            };
            if !rows.is_empty() && send.send(Ok(rows)).is_err() {
                return;
            }
            if let Some(e) = error {
                let _ = send.send(Err(e));
            }
        });
        Ok(Source {
            name: super::file_name(path),
            schema: Schema::new(fields),
            batches,
            batch: Vec::new().into_iter(),
            n: 0,
        })
    }
}

impl RecordSource for Source {
    fn schema(&self) -> &Schema {
        &self.schema
    }

    fn next_item(&mut self) -> Result<Option<Item>, DataError> {
        loop {
            if let Some(values) = self.batch.next() {
                self.n += 1;
                return Ok(Some(Item::Row(Row {
                    row: self.n,
                    values,
                })));
            }
            match self.batches.recv() {
                Ok(Ok(rows)) => self.batch = rows.into_iter(),
                Ok(Err(e)) => {
                    return Err(DataError::new(
                        Location::file(&self.name).with_row(self.n + 1),
                        e,
                    ));
                }
                Err(_) => return Ok(None),
            }
        }
    }

    fn name(&self) -> String {
        self.name.clone()
    }
}
