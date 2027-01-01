//! Apache Parquet files: `parquet-input` and `parquet-output`.
//!
//! Types map both ways without losing digits: Parquet `DECIMAL(p,s)` is a
//! Hoppin decimal with the same precision and scale, integers are 64-bit,
//! dates are days, timestamps are microseconds without a time zone
//! (a column stored with a zone is read as UTC).

use std::fs::File;
use std::path::Path;
use std::sync::Arc;

use arrow_array::RecordBatchReader;
use arrow_array::cast::AsArray;
use arrow_array::types::{
    Date32Type, Date64Type, Decimal128Type, Float16Type, Float32Type, Float64Type, Int8Type,
    Int16Type, Int32Type, Int64Type, TimestampMicrosecondType, TimestampMillisecondType,
    TimestampNanosecondType, TimestampSecondType, UInt8Type, UInt16Type, UInt32Type, UInt64Type,
};
use arrow_array::{
    Array, ArrayRef, BooleanArray, Date32Array, Decimal128Array, Float64Array, Int64Array,
    RecordBatch, TimestampMicrosecondArray,
};
use arrow_schema::{DataType as A, Field as AField, Schema as ASchema, TimeUnit};
use chrono::{Datelike, NaiveDate, Timelike};
use hoppin_core::data::{
    DataError, DataType, Field, Item, Location, RecordSource, Row, Schema, Value,
};
use hoppin_core::date::{Date, Timestamp};
use hoppin_core::output::OutputFile;
use parquet::arrow::ArrowWriter;
use parquet::arrow::ProjectionMask;
use parquet::arrow::arrow_reader::{ParquetRecordBatchReader, ParquetRecordBatchReaderBuilder};
use parquet::basic::{Compression, ZstdLevel};
use parquet::file::properties::WriterProperties;

mod range;
pub use range::ParquetRange;

/// Rows per record batch, read or written.
pub(crate) const BATCH: usize = 8192;

/// `compression` of `parquet-output`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParquetCompression {
    Snappy,
    Zstd,
    None,
}

impl ParquetCompression {
    /// `None` (not set) is Snappy, the common default of Spark and Hop.
    pub fn parse(s: Option<&str>) -> Result<ParquetCompression, String> {
        match s.map(|s| s.trim().to_ascii_lowercase()).as_deref() {
            None | Some("snappy") => Ok(ParquetCompression::Snappy),
            Some("zstd") => Ok(ParquetCompression::Zstd),
            Some("none" | "uncompressed") => Ok(ParquetCompression::None),
            Some(other) => Err(format!(
                "`compression` must be \"snappy\", \"zstd\" or \"none\", not \"{other}\""
            )),
        }
    }
}

pub struct ParquetSource {
    name: String,
    schema: Schema,
    reader: ParquetRecordBatchReader,
    batch: Option<RecordBatch>,
    /// Where each column of `schema` is in a batch (names can repeat in a
    /// file, so they cannot be looked up by name).
    index: Vec<usize>,
    /// Next row in `batch`.
    at: usize,
    /// Rows handed out so far; with a range, the number in the file of the
    /// last row looked at.
    n: u64,
    /// The range, and where its column is in a batch.
    range: Option<(range::Bounds, usize)>,
    /// First row number and length of each row group that is read.
    spans: std::collections::VecDeque<(u64, u64)>,
}

impl ParquetSource {
    /// Opens `path`; `columns` picks columns in this order (empty: all).
    pub fn open(path: &Path, columns: &[String]) -> Result<ParquetSource, String> {
        Self::open_range(path, columns, None)
    }

    /// [`ParquetSource::open`], keeping only the rows in `range`, whose
    /// column must be one of those read.
    pub fn open_range(
        path: &Path,
        columns: &[String],
        range: Option<&ParquetRange>,
    ) -> Result<ParquetSource, String> {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let file = File::open(path).map_err(|e| e.to_string())?;
        let builder = ParquetRecordBatchReaderBuilder::try_new(file)
            .map_err(|e| format!("not a Parquet file: {e}"))?;
        let all = builder.schema().clone();
        let bounds = match range {
            Some(r) => {
                if !columns.is_empty() && !columns.contains(&r.column) {
                    return Err(format!(
                        "range column `{}` must be one of `columns`",
                        r.column
                    ));
                }
                Some(range::Bounds::new(r, &all)?)
            }
            None => None,
        };
        let mut spans = std::collections::VecDeque::new();
        let builder = match &bounds {
            Some(b) => {
                let (keep, kept) = b.groups(builder.metadata());
                spans = kept.into();
                builder.with_row_groups(keep)
            }
            None => builder,
        };
        let builder = if columns.is_empty() {
            builder
        } else {
            let mut roots = Vec::new();
            for c in columns {
                let Some(i) = all.fields().iter().position(|f| f.name() == c) else {
                    let names: Vec<&str> = all.fields().iter().map(|f| f.name().as_str()).collect();
                    return Err(format!(
                        "column `{c}` is not in the file{}; its columns are: {}",
                        crate::suggest::closest(c, names.iter().copied())
                            .map(|s| format!(" (did you mean `{s}`?)"))
                            .unwrap_or_default(),
                        names.join(", ")
                    ));
                };
                roots.push(i);
            }
            let mask = ProjectionMask::roots(builder.parquet_schema(), roots);
            builder.with_projection(mask)
        };
        let reader = builder
            .with_batch_size(BATCH)
            .build()
            .map_err(|e| e.to_string())?;
        // A projection keeps the file's column order; `columns` sets ours.
        let fields: Vec<Field> = reader
            .schema()
            .fields()
            .iter()
            .map(|f| Field::new(f.name().clone(), hoppin_type(f.data_type())))
            .collect();
        let index: Vec<usize> = if columns.is_empty() {
            (0..fields.len()).collect()
        } else {
            columns
                .iter()
                .map(|c| fields.iter().position(|f| &f.name == c).expect("checked"))
                .collect()
        };
        let mut taken: Vec<Field> = Vec::with_capacity(index.len());
        for &i in &index {
            let mut f = fields[i].clone();
            let mut n = 1;
            while taken.iter().any(|t| t.name == f.name) {
                f.name = format!("{}_{n}", fields[i].name);
                n += 1;
            }
            taken.push(f);
        }
        let schema = Schema::new(taken);
        let range = bounds.map(|b| {
            // A projection keeps the file's order, so the column's position
            // among those read is found by name.
            let name = all.field(b.root).name();
            let at = fields
                .iter()
                .position(|f| &f.name == name)
                .expect("checked");
            (b, at)
        });
        Ok(ParquetSource {
            name,
            schema,
            reader,
            index,
            batch: None,
            at: 0,
            n: 0,
            range,
            spans,
        })
    }
}

/// The Hoppin type of an Arrow column (other types are read as text).
pub(crate) fn hoppin_type(t: &A) -> DataType {
    match t {
        A::Boolean => DataType::Boolean,
        A::Int8 | A::Int16 | A::Int32 | A::Int64 | A::UInt8 | A::UInt16 | A::UInt32 => {
            DataType::Integer
        }
        A::UInt64 => DataType::Decimal {
            precision: 20,
            scale: 0,
        },
        A::Float16 | A::Float32 | A::Float64 => DataType::Float,
        A::Decimal128(p, s) | A::Decimal256(p, s) if *s >= 0 => DataType::Decimal {
            precision: (*p).min(38),
            scale: (*s as u8).min(37),
        },
        A::Date32 | A::Date64 => DataType::Date,
        A::Timestamp(_, _) => DataType::Timestamp,
        _ => DataType::String,
    }
}

impl ParquetSource {
    /// Makes `batch` hold the row at `at`; `false` at the end.
    fn fill(&mut self) -> Result<bool, DataError> {
        loop {
            if let Some(b) = &self.batch
                && self.at < b.num_rows()
            {
                return Ok(true);
            }
            match self.reader.next() {
                None => return Ok(false),
                Some(Err(e)) => {
                    return Err(DataError::new(
                        Location::file(&self.name).with_row(self.n + 1),
                        e.to_string(),
                    ));
                }
                Some(Ok(b)) => {
                    self.batch = Some(b);
                    self.at = 0;
                }
            }
        }
    }
}

impl RecordSource for ParquetSource {
    fn schema(&self) -> &Schema {
        &self.schema
    }

    fn next_item(&mut self) -> Result<Option<Item>, DataError> {
        loop {
            if !self.fill()? {
                return Ok(None);
            }
            // Row numbers stay those of the file when groups are skipped.
            if let Some(span) = self.spans.front_mut() {
                if span.1 == 0 {
                    self.spans.pop_front();
                    continue;
                }
                self.n = span.0 - 1;
                span.0 += 1;
                span.1 -= 1;
            }
            let i = self.at;
            if let (Some((bounds, at)), Some(b)) = (&self.range, &self.batch)
                && !bounds.has(b, *at, i)
            {
                self.at += 1;
                continue;
            }
            break;
        }
        let b = self.batch.as_ref().expect("a batch");
        let i = self.at;
        self.at += 1;
        self.n += 1;
        let mut values = Vec::with_capacity(self.schema.fields.len());
        for (f, &at) in self.schema.fields.iter().zip(&self.index) {
            let col = b.column(at);
            let v = value(col.as_ref(), i).map_err(|e| {
                DataError::new(
                    Location::file(&self.name)
                        .with_row(self.n)
                        .with_column(&f.name),
                    e,
                )
            })?;
            values.push(v);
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

fn date_of(d: NaiveDate) -> Result<Date, String> {
    Date::new(
        u16::try_from(d.year()).map_err(|_| format!("date {d} is out of range"))?,
        d.month() as u8,
        d.day() as u8,
    )
    .ok_or_else(|| format!("date {d} is out of range"))
}

fn timestamp_of(t: chrono::NaiveDateTime) -> Result<Timestamp, String> {
    Ok(Timestamp {
        date: date_of(t.date())?,
        hour: t.hour() as u8,
        minute: t.minute() as u8,
        second: t.second() as u8,
        nanos: t.nanosecond(),
    })
}

fn epoch() -> NaiveDate {
    NaiveDate::from_ymd_opt(1970, 1, 1).expect("valid")
}

/// `12345` with scale 2 is `123.45`.
fn decimal_text(v: i128, scale: i8) -> String {
    if scale <= 0 {
        let mut s = v.to_string();
        if v != 0 {
            s.extend(std::iter::repeat_n('0', (-scale) as usize));
        }
        return s;
    }
    let scale = scale as usize;
    let digits = v.unsigned_abs().to_string();
    let digits = format!("{digits:0>width$}", width = scale + 1);
    let (int, frac) = digits.split_at(digits.len() - scale);
    format!("{}{int}.{frac}", if v < 0 { "-" } else { "" })
}

pub(crate) fn value(col: &dyn Array, i: usize) -> Result<Value, String> {
    if col.is_null(i) {
        return Ok(Value::Null);
    }
    Ok(match col.data_type() {
        A::Boolean => Value::Bool(col.as_boolean().value(i)),
        A::Int8 => Value::Int(col.as_primitive::<Int8Type>().value(i).into()),
        A::Int16 => Value::Int(col.as_primitive::<Int16Type>().value(i).into()),
        A::Int32 => Value::Int(col.as_primitive::<Int32Type>().value(i).into()),
        A::Int64 => Value::Int(col.as_primitive::<Int64Type>().value(i)),
        A::UInt8 => Value::Int(col.as_primitive::<UInt8Type>().value(i).into()),
        A::UInt16 => Value::Int(col.as_primitive::<UInt16Type>().value(i).into()),
        A::UInt32 => Value::Int(col.as_primitive::<UInt32Type>().value(i).into()),
        A::UInt64 => Value::Decimal(col.as_primitive::<UInt64Type>().value(i).to_string()),
        A::Float16 => Value::Float(short(col.as_primitive::<Float16Type>().value(i).to_f32())),
        A::Float32 => Value::Float(short(col.as_primitive::<Float32Type>().value(i))),
        A::Float64 => Value::Float(col.as_primitive::<Float64Type>().value(i)),
        A::Decimal128(_, s) if *s >= 0 => Value::Decimal(decimal_text(
            col.as_primitive::<Decimal128Type>().value(i),
            *s,
        )),
        A::Date32 => {
            let days = col.as_primitive::<Date32Type>().value(i);
            let d = epoch()
                .checked_add_signed(chrono::Duration::days(days.into()))
                .ok_or("date out of range")?;
            Value::Date(date_of(d)?)
        }
        A::Date64 => {
            let ms = col.as_primitive::<Date64Type>().value(i);
            let t = chrono::DateTime::from_timestamp_millis(ms).ok_or("date out of range")?;
            Value::Date(date_of(t.date_naive())?)
        }
        A::Timestamp(unit, _) => {
            let t = match unit {
                TimeUnit::Second => chrono::DateTime::from_timestamp(
                    col.as_primitive::<TimestampSecondType>().value(i),
                    0,
                ),
                TimeUnit::Millisecond => chrono::DateTime::from_timestamp_millis(
                    col.as_primitive::<TimestampMillisecondType>().value(i),
                ),
                TimeUnit::Microsecond => chrono::DateTime::from_timestamp_micros(
                    col.as_primitive::<TimestampMicrosecondType>().value(i),
                ),
                TimeUnit::Nanosecond => Some(chrono::DateTime::from_timestamp_nanos(
                    col.as_primitive::<TimestampNanosecondType>().value(i),
                )),
            }
            .ok_or("timestamp out of range")?;
            Value::Timestamp(timestamp_of(t.naive_utc())?)
        }
        A::Utf8 => Value::Text(col.as_string::<i32>().value(i).to_string()),
        A::LargeUtf8 => Value::Text(col.as_string::<i64>().value(i).to_string()),
        A::Utf8View => Value::Text(col.as_string_view().value(i).to_string()),
        // Binary columns as databases give them.
        A::Binary => hex(col.as_binary::<i32>().value(i)),
        A::LargeBinary => hex(col.as_binary::<i64>().value(i)),
        A::BinaryView => hex(col.as_binary_view().value(i)),
        A::FixedSizeBinary(_) => hex(col.as_fixed_size_binary().value(i)),
        A::List(_) | A::LargeList(_) | A::FixedSizeList(..) | A::Struct(_) | A::Map(..) => {
            Value::Text(json(col, i)?.to_string())
        }
        _ => {
            // Decimal256 and times: their text form.
            let options = arrow_cast::display::FormatOptions::default();
            let f = arrow_cast::display::ArrayFormatter::try_new(col, &options)
                .map_err(|e| e.to_string())?;
            Value::Text(f.value(i).to_string())
        }
    })
}

/// A 32-bit float with the digits it has, not those of the nearest 64-bit
/// one (`0.1`, not `0.10000000149011612`).
fn short(x: f32) -> f64 {
    x.to_string().parse().unwrap_or_else(|_| x.into())
}

fn hex(bytes: &[u8]) -> Value {
    use std::fmt::Write;
    let mut s = String::with_capacity(2 + bytes.len() * 2);
    s.push_str("0x");
    for b in bytes {
        let _ = write!(s, "{b:02X}");
    }
    Value::Text(s)
}

/// A list, structure or map value as JSON.
fn json(col: &dyn Array, i: usize) -> Result<serde_json::Value, String> {
    use serde_json::Value as J;
    if col.is_null(i) {
        return Ok(J::Null);
    }
    let items = |values: ArrayRef| {
        (0..values.len())
            .map(|k| json(values.as_ref(), k))
            .collect::<Result<Vec<J>, String>>()
            .map(J::Array)
    };
    let object = |s: &arrow_array::StructArray, at: usize| {
        s.fields()
            .iter()
            .zip(s.columns())
            .map(|(f, c)| Ok((f.name().clone(), json(c.as_ref(), at)?)))
            .collect::<Result<serde_json::Map<String, J>, String>>()
            .map(J::Object)
    };
    match col.data_type() {
        A::List(_) => items(col.as_list::<i32>().value(i)),
        A::LargeList(_) => items(col.as_list::<i64>().value(i)),
        A::FixedSizeList(..) => items(col.as_fixed_size_list().value(i)),
        A::Struct(_) => object(col.as_struct(), i),
        // Entries of a key and a value.
        A::Map(..) => {
            let entries = col.as_map().value(i);
            let (keys, values) = (entries.column(0), entries.column(1));
            (0..entries.len())
                .map(|k| {
                    let key = value(keys.as_ref(), k)?.to_string();
                    Ok((key, json(values.as_ref(), k)?))
                })
                .collect::<Result<serde_json::Map<String, J>, String>>()
                .map(J::Object)
        }
        _ => Ok(match value(col, i)? {
            Value::Null => J::Null,
            Value::Bool(b) => J::Bool(b),
            Value::Int(n) => J::from(n),
            Value::Float(x) => serde_json::Number::from_f64(x).map_or(J::Null, J::Number),
            // Digit for digit.
            Value::Decimal(d) => d.parse().map_or_else(|_| J::String(d), J::Number),
            other => J::String(other.to_string()),
        }),
    }
}

/// Writes rows to a Parquet file, one row group per 8192 rows at most
/// (Parquet's writer merges them up to its own row-group size).
pub struct ParquetWriter {
    file: Option<OutputFile>,
    compression: ParquetCompression,
    writer: Option<ArrowWriter<OutputFile>>,
    schema: Option<Arc<ASchema>>,
    /// The columns; the scale of a decimal whose type does not say it is
    /// taken from the first batch, when the file is started.
    fields: Vec<Field>,
    rows: Vec<Vec<Value>>,
    /// Rows written so far (for messages).
    n: u64,
}

impl ParquetWriter {
    pub fn new(file: OutputFile, compression: ParquetCompression) -> ParquetWriter {
        ParquetWriter {
            file: Some(file),
            compression,
            writer: None,
            schema: None,
            fields: Vec::new(),
            rows: Vec::new(),
            n: 0,
        }
    }

    pub fn begin(&mut self, schema: &Schema) -> Result<(), String> {
        self.fields = schema.fields.clone();
        if !self.fields.iter().any(|f| scale_unknown(f.ty)) {
            self.start()?;
        }
        Ok(())
    }

    fn start(&mut self) -> Result<(), String> {
        let schema_ref = arrow_schema(&self.fields);
        let props = WriterProperties::builder()
            .set_compression(match self.compression {
                ParquetCompression::Snappy => Compression::SNAPPY,
                ParquetCompression::Zstd => Compression::ZSTD(ZstdLevel::default()),
                ParquetCompression::None => Compression::UNCOMPRESSED,
            })
            .set_created_by(format!("hoppin {}", env!("CARGO_PKG_VERSION")))
            .build();
        let file = self.file.take().expect("begin once");
        self.writer = Some(
            ArrowWriter::try_new(file, schema_ref.clone(), Some(props))
                .map_err(|e| e.to_string())?,
        );
        self.schema = Some(schema_ref);
        Ok(())
    }

    pub fn write(&mut self, row: &Row) -> Result<(), String> {
        self.rows.push(row.values.clone());
        if self.rows.len() >= BATCH {
            self.flush_rows()?;
        }
        Ok(())
    }

    fn flush_rows(&mut self) -> Result<(), String> {
        if self.rows.is_empty() {
            return Ok(());
        }
        let rows = std::mem::take(&mut self.rows);
        if self.writer.is_none() {
            find_scales(&mut self.fields, &rows);
            self.start()?;
        }
        let first = self.n + 1;
        let columns = self
            .fields
            .iter()
            .enumerate()
            .map(|(c, f)| column(f, c, &rows, first))
            .collect::<Result<Vec<ArrayRef>, String>>()?;
        let batch = RecordBatch::try_new(self.schema.clone().expect("begun"), columns)
            .map_err(|e| e.to_string())?;
        self.writer
            .as_mut()
            .expect("begun")
            .write(&batch)
            .map_err(|e| e.to_string())?;
        self.n += rows.len() as u64;
        Ok(())
    }

    pub fn finish(&mut self) -> Result<(), String> {
        self.flush_rows()?;
        if self.writer.is_none() {
            self.start()?;
        }
        let writer = self.writer.take().expect("begun");
        self.file = Some(writer.into_inner().map_err(|e| e.to_string())?);
        Ok(())
    }

    /// The finished file, to commit with the other outputs.
    pub fn into_file(&mut self) -> Option<OutputFile> {
        self.file.take()
    }
}

/// A decimal as database drivers report `NUMERIC` and `DECIMAL` columns:
/// without their precision and scale.
pub(crate) fn scale_unknown(t: DataType) -> bool {
    matches!(
        t,
        DataType::Decimal {
            precision: 38,
            scale: 0
        }
    )
}

/// Gives such columns the most digits after the point that `rows` has, as
/// far as the digits before it leave room.
pub(crate) fn find_scales(fields: &mut [Field], rows: &[Vec<Value>]) {
    for (c, f) in fields.iter_mut().enumerate() {
        if !scale_unknown(f.ty) {
            continue;
        }
        let (mut before, mut after) = (0, 0);
        for row in rows {
            let text = match row.get(c) {
                None | Some(Value::Null) => continue,
                Some(v) => v.to_string(),
            };
            let digits = text.trim().trim_start_matches(['-', '+']);
            let (int, frac) = digits.split_once('.').unwrap_or((digits, ""));
            before = before.max(int.trim_start_matches('0').len());
            after = after.max(frac.len());
        }
        f.ty = DataType::Decimal {
            precision: 38,
            scale: after.min(38_usize.saturating_sub(before)) as u8,
        };
    }
}

/// The Arrow schema for Hoppin columns (every column nullable).
pub fn arrow_schema(fields: &[Field]) -> Arc<ASchema> {
    Arc::new(ASchema::new(
        fields
            .iter()
            .map(|f| AField::new(f.name.clone(), arrow_type(f.ty), true))
            .collect::<Vec<_>>(),
    ))
}

/// Rows as an Arrow record batch with [`arrow_schema`]'s schema for
/// `fields`. `first`: the number of the first row (for messages).
pub fn record_batch(
    schema: Arc<ASchema>,
    fields: &[Field],
    rows: &[Vec<Value>],
    first: u64,
) -> Result<RecordBatch, String> {
    let columns = fields
        .iter()
        .enumerate()
        .map(|(c, f)| column(f, c, rows, first))
        .collect::<Result<Vec<ArrayRef>, String>>()?;
    RecordBatch::try_new(schema, columns).map_err(|e| e.to_string())
}

fn arrow_type(t: DataType) -> A {
    match t {
        DataType::Boolean => A::Boolean,
        DataType::Integer => A::Int64,
        DataType::Decimal { precision, scale } => {
            let p = precision.clamp(1, 38);
            A::Decimal128(p, (scale.min(p)) as i8)
        }
        DataType::Float => A::Float64,
        DataType::String => A::Utf8,
        DataType::Date => A::Date32,
        DataType::Timestamp => A::Timestamp(TimeUnit::Microsecond, None),
    }
}

/// `"123.4"` at scale 2 is 12340; more digits after the point than the
/// scale (other than trailing zeros) is an error, never a rounding.
fn scaled(text: &str, scale: u8) -> Result<i128, String> {
    let (neg, digits) = match text.strip_prefix('-') {
        Some(d) => (true, d),
        None => (false, text.strip_prefix('+').unwrap_or(text)),
    };
    let (int, frac) = digits.split_once('.').unwrap_or((digits, ""));
    let frac = frac.trim_end_matches('0');
    if frac.len() > scale as usize {
        return Err(format!(
            "{text} has more than {scale} digits after the point; round it first (for example with a calc step) or widen the column's scale"
        ));
    }
    let bad = || format!("{text} is not a decimal number");
    if int.is_empty() && frac.is_empty() {
        return Err(bad());
    }
    let mut v: i128 = 0;
    for b in int.bytes().chain(frac.bytes()) {
        if !b.is_ascii_digit() {
            return Err(bad());
        }
        v = v
            .checked_mul(10)
            .and_then(|v| v.checked_add(i128::from(b - b'0')))
            .ok_or_else(bad)?;
    }
    for _ in frac.len()..scale as usize {
        v = v.checked_mul(10).ok_or_else(bad)?;
    }
    Ok(if neg { -v } else { v })
}

fn column(f: &Field, c: usize, rows: &[Vec<Value>], first: u64) -> Result<ArrayRef, String> {
    let at = |r: usize, e: String| format!("row {}, column `{}`: {e}", first + r as u64, f.name);
    static NULL: Value = Value::Null;
    fn at_ref(r: &[Value], c: usize) -> &Value {
        r.get(c).unwrap_or(&NULL)
    }
    Ok(match f.ty {
        DataType::Boolean => {
            let mut out = Vec::with_capacity(rows.len());
            for (r, row) in rows.iter().enumerate() {
                out.push(match at_ref(row, c) {
                    Value::Null => None,
                    Value::Bool(b) => Some(*b),
                    v => match v.to_string().to_ascii_lowercase().as_str() {
                        "true" | "1" => Some(true),
                        "false" | "0" => Some(false),
                        other => return Err(at(r, format!("`{other}` is not true or false"))),
                    },
                });
            }
            Arc::new(BooleanArray::from(out))
        }
        DataType::Integer => {
            let mut out = Vec::with_capacity(rows.len());
            for (r, row) in rows.iter().enumerate() {
                out.push(match at_ref(row, c) {
                    Value::Null => None,
                    Value::Int(i) => Some(*i),
                    v => {
                        let t = v.to_string();
                        Some(t.trim().parse::<i64>().map_err(|_| {
                            let digits = t.trim().trim_start_matches('-');
                            let why = if !digits.is_empty()
                                && digits.bytes().all(|b| b.is_ascii_digit())
                            {
                                "does not fit a 64-bit integer; cast the column to decimal(20,0) first"
                            } else {
                                "is not a whole number"
                            };
                            at(r, format!("`{t}` {why}"))
                        })?)
                    }
                });
            }
            Arc::new(Int64Array::from(out))
        }
        DataType::Decimal { precision, scale } => {
            let p = precision.clamp(1, 38);
            let s = scale.min(p);
            let mut out = Vec::with_capacity(rows.len());
            for (r, row) in rows.iter().enumerate() {
                out.push(match at_ref(row, c) {
                    Value::Null => None,
                    Value::Float(x) => Some(scaled(&x.to_string(), s).map_err(|e| at(r, e))?),
                    v => Some(scaled(v.to_string().trim(), s).map_err(|e| at(r, e))?),
                });
            }
            let a = Decimal128Array::from(out)
                .with_precision_and_scale(p, s as i8)
                .map_err(|e| e.to_string())?;
            a.validate_decimal_precision(p).map_err(|_| {
                format!(
                    "column `{}`: a value has more than {p} digits; widen the column (cast to decimal(38,{s}))",
                    f.name
                )
            })?;
            Arc::new(a)
        }
        DataType::Float => {
            let mut out = Vec::with_capacity(rows.len());
            for (r, row) in rows.iter().enumerate() {
                out.push(match at_ref(row, c) {
                    Value::Null => None,
                    Value::Float(x) => Some(*x),
                    Value::Int(i) => Some(*i as f64),
                    v => {
                        let t = v.to_string();
                        Some(
                            t.trim()
                                .parse::<f64>()
                                .map_err(|_| at(r, format!("`{t}` is not a number")))?,
                        )
                    }
                });
            }
            Arc::new(Float64Array::from(out))
        }
        DataType::String => {
            let mut b =
                arrow_array::builder::StringBuilder::with_capacity(rows.len(), rows.len() * 8);
            for row in rows {
                match at_ref(row, c) {
                    Value::Null => b.append_null(),
                    Value::Text(t) => b.append_value(t),
                    v => b.append_value(v.to_string()),
                }
            }
            Arc::new(b.finish())
        }
        DataType::Date => {
            let mut out = Vec::with_capacity(rows.len());
            for (r, row) in rows.iter().enumerate() {
                out.push(match at_ref(row, c) {
                    Value::Null => None,
                    Value::Date(d) => Some(days(*d)),
                    Value::Timestamp(t) => Some(days(t.date)),
                    v => return Err(at(r, format!("`{v}` is not a date; cast it first"))),
                });
            }
            Arc::new(Date32Array::from(out))
        }
        DataType::Timestamp => {
            let mut out = Vec::with_capacity(rows.len());
            for (r, row) in rows.iter().enumerate() {
                out.push(match at_ref(row, c) {
                    Value::Null => None,
                    Value::Timestamp(t) => {
                        if t.nanos % 1000 != 0 {
                            return Err(at(
                                r,
                                format!(
                                    "{t} has nanoseconds; Parquet timestamps here keep microseconds"
                                ),
                            ));
                        }
                        Some(
                            i64::from(days(t.date)) * 86_400_000_000
                                + (i64::from(t.hour) * 3600
                                    + i64::from(t.minute) * 60
                                    + i64::from(t.second))
                                    * 1_000_000
                                + i64::from(t.nanos / 1000),
                        )
                    }
                    Value::Date(d) => Some(i64::from(days(*d)) * 86_400_000_000),
                    v => return Err(at(r, format!("`{v}` is not a timestamp; cast it first"))),
                });
            }
            Arc::new(TimestampMicrosecondArray::from(out))
        }
    })
}

/// Days since 1970-01-01 (proleptic Gregorian; Howard Hinnant's
/// days_from_civil).
fn days(d: Date) -> i32 {
    let (m, dd) = (i64::from(d.month), i64::from(d.day));
    let y = i64::from(d.year) - i64::from(m <= 2);
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + dd - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    (era * 146_097 + doe - 719_468) as i32
}

#[cfg(test)]
#[path = "../tests/unit/parquet_tests.rs"]
mod tests;

/// `parquet-read`: each row names a file, and the step yields the row once
/// for every row of that file, with the file's columns added.
pub(crate) struct ParquetRead {
    step: String,
    file_column: String,
    columns: Vec<(String, DataType)>,
    base_dir: std::path::PathBuf,
    at: usize,
}

impl ParquetRead {
    pub(crate) fn new(
        step: &str,
        file_column: String,
        columns: Vec<(String, DataType)>,
        base_dir: std::path::PathBuf,
    ) -> ParquetRead {
        ParquetRead {
            step: step.to_string(),
            file_column,
            columns,
            base_dir,
            at: 0,
        }
    }

    fn failed(&self, row: u64, why: impl std::fmt::Display) -> DataError {
        DataError::new(
            Location::default().with_row(row),
            format!("step `{}` (parquet-read): {why}", self.step),
        )
    }
}

impl crate::Transform for ParquetRead {
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        self.at = input.index_of(&self.file_column).ok_or_else(|| {
            self.failed(0, crate::suggest::unknown_column(&self.file_column, input))
        })?;
        let mut out = input.clone();
        for (name, ty) in &self.columns {
            if out.index_of(name).is_some() {
                return Err(self.failed(0, format!("the column `{name}` is already there")));
            }
            out.fields.push(Field::new(name.clone(), *ty));
        }
        Ok(out)
    }

    fn apply(&mut self, row: Row) -> Result<crate::Outcome, DataError> {
        let file = match &row.values[self.at] {
            // Hop passes over a row without a file name.
            Value::Null => return Ok(crate::Outcome::Skip),
            value => value.to_string(),
        };
        let path = crate::definition::resolve_path(&file, &self.base_dir);
        let names: Vec<String> = self.columns.iter().map(|c| c.0.clone()).collect();
        let mut source = ParquetSource::open(&path, &names)
            .map_err(|e| self.failed(row.row, format!("{}: {e}", path.display())))?;
        let mut out = Vec::new();
        while let Some(item) = source.next_item()? {
            let found = match item {
                Item::Row(found) => found,
                Item::Rejected(r) => return Err(self.failed(row.row, r.reason)),
            };
            let mut next = row.clone();
            for (value, (_, ty)) in found.values.iter().zip(&self.columns) {
                next.values
                    .push(crate::transform::cast(value, *ty).map_err(|e| self.failed(row.row, e))?);
            }
            out.push(next);
        }
        Ok(match out.len() {
            0 => crate::Outcome::Skip,
            1 => crate::Outcome::Keep(out.remove(0)),
            _ => crate::Outcome::Many(out),
        })
    }
}
