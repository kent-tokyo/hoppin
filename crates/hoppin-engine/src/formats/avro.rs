//! Avro object container files.
//!
//! `decimal(p,s)` stays exact in both directions, dates are Avro dates and
//! timestamps are local timestamps (no time zone) in microseconds. Nested
//! records, arrays and maps are read as JSON text.

use std::fs::File;
use std::io::BufReader;
use std::path::Path;

use apache_avro::types::Value as Avro;
use apache_avro::{Codec, DeflateSettings, Reader, Schema as AvroSchema, ZstandardSettings};
use base64::Engine;
use chrono::{Datelike, NaiveDate, Timelike};
use hoppin_core::data::{
    DataError, DataType, Field, Item, Location, RecordSource, Row, Schema, Value,
};
use hoppin_core::date::{Date, Timestamp};
use hoppin_core::output::OutputFile;

/// The column type of a field schema, and the decimal scale it was stored
/// with.
fn column_type(s: &AvroSchema) -> (DataType, usize) {
    let decimal = |p: usize, s: usize| DataType::Decimal {
        precision: p.clamp(1, 38) as u8,
        scale: s.min(37) as u8,
    };
    match s {
        AvroSchema::Boolean => (DataType::Boolean, 0),
        AvroSchema::Int | AvroSchema::Long => (DataType::Integer, 0),
        AvroSchema::Float | AvroSchema::Double => (DataType::Float, 0),
        AvroSchema::Decimal(d) if d.precision.get() <= 38 => {
            (decimal(d.precision.get(), d.scale), d.scale)
        }
        AvroSchema::Decimal(d) => (DataType::String, d.scale),
        AvroSchema::Date => (DataType::Date, 0),
        AvroSchema::TimestampMillis
        | AvroSchema::TimestampMicros
        | AvroSchema::TimestampNanos
        | AvroSchema::LocalTimestampMillis
        | AvroSchema::LocalTimestampMicros
        | AvroSchema::LocalTimestampNanos => (DataType::Timestamp, 0),
        AvroSchema::Union(u) => {
            let mut others = u.variants().iter().filter(|v| **v != AvroSchema::Null);
            match (others.next(), others.next()) {
                (Some(only), None) => column_type(only),
                _ => (DataType::String, 0),
            }
        }
        _ => (DataType::String, 0),
    }
}

pub struct Source {
    name: String,
    reader: Reader<'static, BufReader<File>>,
    schema: Schema,
    /// For each column: the field's position in a record and its scale.
    from: Vec<(usize, usize)>,
    n: u64,
}

impl Source {
    pub fn open(path: &Path, columns: &[String]) -> Result<Source, String> {
        let file = File::open(path).map_err(|e| e.to_string())?;
        let reader =
            Reader::new(BufReader::new(file)).map_err(|e| format!("not an Avro file: {e}"))?;
        let AvroSchema::Record(record) = reader.writer_schema() else {
            return Err("the Avro file does not hold records, so it has no columns".into());
        };
        let names: Vec<String> = record.fields.iter().map(|f| f.name.clone()).collect();
        let picked = super::pick(&names, columns)?;
        let mut from = Vec::new();
        let mut fields = Vec::new();
        for i in picked {
            let (ty, scale) = column_type(&record.fields[i].schema);
            fields.push(Field::new(names[i].clone(), ty));
            from.push((i, scale));
        }
        Ok(Source {
            name: super::file_name(path),
            reader,
            schema: Schema::new(fields),
            from,
            n: 0,
        })
    }
}

fn epoch() -> NaiveDate {
    NaiveDate::from_ymd_opt(1970, 1, 1).expect("valid")
}

fn date_of(d: NaiveDate) -> Result<Date, String> {
    u16::try_from(d.year())
        .ok()
        .and_then(|y| Date::new(y, d.month() as u8, d.day() as u8))
        .ok_or_else(|| format!("date {d} is out of range"))
}

fn timestamp(t: Option<chrono::DateTime<chrono::Utc>>) -> Result<Value, String> {
    let t = t.ok_or("timestamp out of range")?.naive_utc();
    Ok(Value::Timestamp(Timestamp {
        date: date_of(t.date())?,
        hour: t.hour() as u8,
        minute: t.minute() as u8,
        second: t.second() as u8,
        nanos: t.nanosecond(),
    }))
}

/// `-12345` at scale 2 is `-123.45`.
fn decimal_text(big_endian: &[u8], scale: usize) -> Result<String, String> {
    if big_endian.len() > 16 || scale > 38 {
        return Err("a decimal with more than 38 digits".into());
    }
    let negative = big_endian.first().is_some_and(|b| b & 0x80 != 0);
    let mut bytes = [if negative { 0xFF } else { 0 }; 16];
    bytes[16 - big_endian.len()..].copy_from_slice(big_endian);
    let v = i128::from_be_bytes(bytes);
    let digits = format!("{:0>width$}", v.unsigned_abs(), width = scale + 1);
    let (int, frac) = digits.split_at(digits.len() - scale);
    Ok(format!(
        "{}{int}{}{frac}",
        if v < 0 { "-" } else { "" },
        if scale > 0 { "." } else { "" }
    ))
}

fn value(v: Avro, scale: usize) -> Result<Value, String> {
    Ok(match v {
        Avro::Null => Value::Null,
        Avro::Union(_, inner) => value(*inner, scale)?,
        Avro::Boolean(b) => Value::Bool(b),
        Avro::Int(i) => Value::Int(i.into()),
        Avro::Long(i) => Value::Int(i),
        Avro::Float(x) => Value::Float(x.into()),
        Avro::Double(x) => Value::Float(x),
        Avro::String(s) => Value::Text(s),
        Avro::Enum(_, s) => Value::Text(s),
        Avro::Decimal(d) => {
            let bytes = Vec::<u8>::try_from(d).map_err(|e| e.to_string())?;
            Value::Decimal(decimal_text(&bytes, scale)?)
        }
        Avro::BigDecimal(d) => Value::Decimal(d.to_plain_string()),
        Avro::Date(days) => Value::Date(date_of(
            epoch()
                .checked_add_signed(chrono::Duration::days(days.into()))
                .ok_or("date out of range")?,
        )?),
        Avro::TimestampMillis(t) | Avro::LocalTimestampMillis(t) => {
            timestamp(chrono::DateTime::from_timestamp_millis(t))?
        }
        Avro::TimestampMicros(t) | Avro::LocalTimestampMicros(t) => {
            timestamp(chrono::DateTime::from_timestamp_micros(t))?
        }
        Avro::TimestampNanos(t) | Avro::LocalTimestampNanos(t) => {
            timestamp(Some(chrono::DateTime::from_timestamp_nanos(t)))?
        }
        other => Value::Text(json(other)?.to_string()),
    })
}

/// Nested values and the types with no column type of their own.
fn json(v: Avro) -> Result<serde_json::Value, String> {
    use serde_json::Value as J;
    Ok(match v {
        Avro::Record(fields) => J::Object(
            fields
                .into_iter()
                .map(|(k, v)| Ok((k, json(v)?)))
                .collect::<Result<_, String>>()?,
        ),
        Avro::Map(map) => {
            let mut entries: Vec<_> = map.into_iter().collect();
            entries.sort_by(|a, b| a.0.cmp(&b.0));
            J::Object(
                entries
                    .into_iter()
                    .map(|(k, v)| Ok((k, json(v)?)))
                    .collect::<Result<_, String>>()?,
            )
        }
        Avro::Array(items) => J::Array(items.into_iter().map(json).collect::<Result<_, _>>()?),
        Avro::Union(_, inner) => json(*inner)?,
        Avro::Bytes(b) | Avro::Fixed(_, b) => {
            J::String(base64::engine::general_purpose::STANDARD.encode(b))
        }
        Avro::Uuid(u) => J::String(u.to_string()),
        Avro::TimeMillis(t) => J::String(time_text(i64::from(t) * 1000)),
        Avro::TimeMicros(t) => J::String(time_text(t)),
        Avro::Duration(_) => return Err("Avro durations are not supported".into()),
        scalar => match value(scalar, 0)? {
            Value::Null => J::Null,
            Value::Bool(b) => J::Bool(b),
            Value::Int(i) => J::from(i),
            Value::Float(x) => serde_json::Number::from_f64(x).map_or(J::Null, J::Number),
            other => J::String(other.to_string()),
        },
    })
}

fn time_text(micros: i64) -> String {
    let s = micros / 1_000_000;
    let fraction = micros % 1_000_000;
    let time = format!("{:02}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60);
    if fraction == 0 {
        time
    } else {
        format!("{time}.{fraction:06}")
    }
}

impl RecordSource for Source {
    fn schema(&self) -> &Schema {
        &self.schema
    }

    fn next_item(&mut self) -> Result<Option<Item>, DataError> {
        let Some(record) = self.reader.next() else {
            return Ok(None);
        };
        self.n += 1;
        let at = Location::file(&self.name).with_row(self.n);
        let fields = match record {
            Ok(Avro::Record(fields)) => fields,
            Ok(_) => return Err(DataError::new(at, "not a record")),
            Err(e) => return Err(DataError::new(at, e.to_string())),
        };
        let mut fields: Vec<Option<Avro>> = fields.into_iter().map(|f| Some(f.1)).collect();
        let mut values = Vec::with_capacity(self.from.len());
        for ((i, scale), column) in self.from.iter().zip(&self.schema.fields) {
            let v = fields
                .get_mut(*i)
                .and_then(Option::take)
                .unwrap_or(Avro::Null);
            values.push(
                value(v, *scale)
                    .map_err(|e| DataError::new(at.clone().with_column(&column.name), e))?,
            );
        }
        Ok(Some(Item::Row(Row {
            row: self.n,
            values,
        })))
    }

    fn name(&self) -> String {
        self.name.clone()
    }
}

/// `compression` of `avro-output`.
pub(crate) fn codec(name: Option<&str>) -> Result<Codec, String> {
    Ok(
        match name.map(|s| s.trim().to_ascii_lowercase()).as_deref() {
            None | Some("null" | "none") => Codec::Null,
            Some("deflate") => Codec::Deflate(DeflateSettings::default()),
            Some("snappy") => Codec::Snappy,
            Some("zstd" | "zstandard") => Codec::Zstandard(ZstandardSettings::default()),
            Some(other) => {
                return Err(format!(
                    "`compression` must be \"null\", \"deflate\", \"snappy\" or \"zstd\", not \"{other}\""
                ));
            }
        },
    )
}

/// Rows per block written.
const BLOCK: usize = 1000;

pub struct Writer {
    file: Option<OutputFile>,
    codec: Codec,
    /// The header and the writer state live as long as the run.
    writer: Option<apache_avro::Writer<'static, OutputFile>>,
    fields: Vec<Field>,
    n: u64,
}

impl Writer {
    pub fn new(file: OutputFile, compression: Option<&str>) -> Result<Writer, String> {
        Ok(Writer {
            file: Some(file),
            codec: codec(compression)?,
            writer: None,
            fields: Vec::new(),
            n: 0,
        })
    }
}

fn field_schema(ty: DataType) -> serde_json::Value {
    use serde_json::json;
    match ty {
        DataType::Boolean => json!("boolean"),
        DataType::Integer => json!("long"),
        DataType::Float => json!("double"),
        DataType::Decimal { precision, scale } => {
            let p = precision.clamp(1, 38);
            json!({"type": "bytes", "logicalType": "decimal", "precision": p, "scale": scale.min(p)})
        }
        DataType::String => json!("string"),
        DataType::Date => json!({"type": "int", "logicalType": "date"}),
        DataType::Timestamp => {
            json!({"type": "long", "logicalType": "local-timestamp-micros"})
        }
    }
}

/// The unscaled number, never rounding.
fn unscaled(text: &str, precision: u8, scale: u8) -> Result<Vec<u8>, String> {
    let (negative, digits) = match text.strip_prefix('-') {
        Some(d) => (true, d),
        None => (false, text.strip_prefix('+').unwrap_or(text)),
    };
    let (int, frac) = digits.split_once('.').unwrap_or((digits, ""));
    let frac = frac.trim_end_matches('0');
    if frac.len() > scale as usize {
        return Err(format!(
            "{text} has more than {scale} digits after the point; round it first or widen the column's scale"
        ));
    }
    let ascii_digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
    if (int.is_empty() && frac.is_empty()) || !ascii_digits(int) || !ascii_digits(frac) {
        return Err(format!("{text} is not a decimal number"));
    }
    let whole = int.trim_start_matches('0');
    if whole.len() + scale as usize > precision as usize {
        return Err(format!(
            "{text} has more digits than decimal({precision},{scale})"
        ));
    }
    let all = format!("{whole}{frac:0<width$}", width = scale as usize);
    let mut v: i128 = if all.is_empty() {
        0
    } else {
        all.parse().map_err(|_| format!("{text} is too large"))?
    };
    if negative {
        v = -v;
    }
    // Two's complement with no more bytes than needed.
    let bytes = v.to_be_bytes();
    let mut from = 0;
    while from < 15
        && ((bytes[from] == 0 && bytes[from + 1] & 0x80 == 0)
            || (bytes[from] == 0xFF && bytes[from + 1] & 0x80 != 0))
    {
        from += 1;
    }
    Ok(bytes[from..].to_vec())
}

fn avro_value(v: &Value, ty: DataType) -> Result<Avro, String> {
    let text = || v.to_string();
    Ok(match ty {
        DataType::Boolean => match v {
            Value::Bool(b) => Avro::Boolean(*b),
            _ => match text().to_ascii_lowercase().as_str() {
                "true" | "1" => Avro::Boolean(true),
                "false" | "0" => Avro::Boolean(false),
                other => return Err(format!("`{other}` is not true or false")),
            },
        },
        DataType::Integer => match v {
            Value::Int(i) => Avro::Long(*i),
            _ => Avro::Long(
                text()
                    .trim()
                    .parse()
                    .map_err(|_| format!("`{}` is not a whole number", text()))?,
            ),
        },
        DataType::Float => match v {
            Value::Float(x) => Avro::Double(*x),
            _ => Avro::Double(
                text()
                    .trim()
                    .parse()
                    .map_err(|_| format!("`{}` is not a number", text()))?,
            ),
        },
        DataType::Decimal { precision, scale } => {
            let p = precision.clamp(1, 38);
            Avro::Decimal(
                apache_avro::Decimal::new(unscaled(text().trim(), p, scale.min(p))?)
                    .map_err(|e| e.to_string())?,
            )
        }
        DataType::String => Avro::String(text()),
        DataType::Date => {
            let d = match v {
                Value::Date(d) => *d,
                _ => hoppin_core::date::parse_date(&text())
                    .ok_or_else(|| format!("`{}` is not a date", text()))?,
            };
            let d = NaiveDate::from_ymd_opt(d.year.into(), d.month.into(), d.day.into())
                .ok_or("date out of range")?;
            Avro::Date(i32::try_from((d - epoch()).num_days()).map_err(|_| "date out of range")?)
        }
        DataType::Timestamp => {
            let t = match v {
                Value::Timestamp(t) => *t,
                _ => hoppin_core::date::parse_timestamp(&text())
                    .ok_or_else(|| format!("`{}` is not a date and time", text()))?,
            };
            let t =
                NaiveDate::from_ymd_opt(t.date.year.into(), t.date.month.into(), t.date.day.into())
                    .and_then(|d| {
                        d.and_hms_nano_opt(t.hour.into(), t.minute.into(), t.second.into(), t.nanos)
                    })
                    .ok_or("timestamp out of range")?;
            if t.nanosecond() % 1000 != 0 {
                return Err("a time with more than 6 digits after the second".into());
            }
            Avro::LocalTimestampMicros(t.and_utc().timestamp_micros())
        }
    })
}

impl super::Writer for Writer {
    fn begin(&mut self, schema: &Schema) -> Result<(), String> {
        let mut fields = Vec::new();
        for f in &schema.fields {
            let valid = f.name.bytes().enumerate().all(|(i, b)| {
                b == b'_' || b.is_ascii_alphabetic() || (i > 0 && b.is_ascii_digit())
            });
            if !valid || f.name.is_empty() {
                return Err(format!(
                    "Avro allows only A-Z, a-z, 0-9 and _ in column names (not starting with a digit), so `{}` cannot be written; add a rename step",
                    f.name
                ));
            }
            fields.push(serde_json::json!({
                "name": f.name,
                "type": ["null", field_schema(f.ty)],
                "default": null,
            }));
        }
        let parsed = AvroSchema::parse(
            serde_json::json!({"type": "record", "name": "row", "fields": fields}),
        )
        .map_err(|e| e.to_string())?;
        // One schema per output step of a run, so this is a few bytes.
        let parsed: &'static AvroSchema = Box::leak(Box::new(parsed));
        let file = self.file.take().expect("begin once");
        self.writer = Some(
            apache_avro::Writer::with_codec(parsed, file, self.codec).map_err(|e| e.to_string())?,
        );
        self.fields = schema.fields.clone();
        Ok(())
    }

    fn write(&mut self, row: &Row) -> Result<(), String> {
        self.n += 1;
        let mut record = Vec::with_capacity(self.fields.len());
        for (f, v) in self.fields.iter().zip(&row.values) {
            let v = if v.is_null() {
                Avro::Union(0, Box::new(Avro::Null))
            } else {
                let v = avro_value(v, f.ty)
                    .map_err(|e| format!("row {}, column `{}`: {e}", self.n, f.name))?;
                Avro::Union(1, Box::new(v))
            };
            record.push((f.name.clone(), v));
        }
        let writer = self.writer.as_mut().expect("begun");
        writer
            .append_value(Avro::Record(record))
            .map_err(|e| e.to_string())?;
        if self.n.is_multiple_of(BLOCK as u64) {
            writer.flush().map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    fn finish(&mut self) -> Result<(), String> {
        let writer = self.writer.take().expect("begun");
        self.file = Some(writer.into_inner().map_err(|e| e.to_string())?);
        Ok(())
    }

    fn take_file(&mut self) -> Option<OutputFile> {
        self.file.take()
    }
}
