//! [`RecordSource`] / [`RecordSink`] adapters, so CSV files plug into
//! `hoppin-engine` pipelines.

use std::io::Write;
use std::path::Path;

use hoppin_core::data::{
    DataError, DataType, Field, Item, Location, RecordSink, RecordSource, Rejected, Row as DataRow,
    Schema, Value,
};

use crate::write::{ConvertOptions, LineEncoder};
use crate::{BadReason, CsvOptions, CsvReader, RecordWindow, Row};

/// Reads a CSV file as records. Every column is `string`; values matching
/// the NULL rule are [`Value::Null`]. Use a `Cast` transform for types.
pub struct CsvSource {
    reader: CsvReader,
    schema: Schema,
    name: String,
}

impl CsvSource {
    pub fn open(path: &Path, options: CsvOptions) -> Result<CsvSource, DataError> {
        Self::open_window(path, options, RecordWindow::default())
    }

    pub fn open_window(
        path: &Path,
        options: CsvOptions,
        window: RecordWindow,
    ) -> Result<CsvSource, DataError> {
        let name = path.to_string_lossy().into_owned();
        let reader = CsvReader::open_window(path, options, window)
            .map_err(|e| DataError::new(Location::file(&name), e.to_string()))?;
        Ok(CsvSource::from_reader(reader, name))
    }

    pub fn open_verified_window(
        path: &Path,
        options: CsvOptions,
        window: RecordWindow,
        digest: [u8; 32],
        bytes: Option<u64>,
    ) -> Result<CsvSource, DataError> {
        let name = path.to_string_lossy().into_owned();
        let reader = CsvReader::open_verified_window(path, options, window, digest, bytes)
            .map_err(|e| DataError::new(Location::file(&name), e.to_string()))?;
        Ok(CsvSource::from_reader(reader, name))
    }

    pub fn from_reader(reader: CsvReader, name: impl Into<String>) -> CsvSource {
        let schema = Schema::new(
            reader
                .headers()
                .iter()
                .map(|h| Field::new(h.clone(), DataType::String))
                .collect(),
        );
        CsvSource {
            reader,
            schema,
            name: name.into(),
        }
    }

    pub fn reader(&self) -> &CsvReader {
        &self.reader
    }
}

impl RecordSource for CsvSource {
    fn schema(&self) -> &Schema {
        &self.schema
    }

    fn next_item(&mut self) -> Result<Option<Item>, DataError> {
        let Some(row) = self.reader.next() else {
            return Ok(None);
        };
        let row = row.map_err(|e| DataError::new(Location::file(&self.name), e.to_string()))?;
        Ok(Some(match row {
            Row::Good(rec) => {
                let options = self.reader.options();
                let values = rec
                    .fields
                    .into_iter()
                    .map(|f| {
                        if options.is_null(&f) {
                            Value::Null
                        } else {
                            Value::Text(f)
                        }
                    })
                    .collect();
                Item::Row(DataRow {
                    row: rec.line,
                    values,
                })
            }
            Row::Bad(bad) => {
                let mut location = Location::file(&self.name).with_row(bad.line);
                if let BadReason::InvalidBytes { column, .. } = bad.reason {
                    location.column = self.schema.fields.get(column - 1).map(|f| f.name.clone());
                }
                Item::Rejected(Rejected {
                    location,
                    reason: bad.reason.to_string(),
                    raw: bad.fields,
                })
            }
        }))
    }

    fn name(&self) -> String {
        self.name.clone()
    }
}

/// Writes records as CSV in any supported encoding, header first. A row
/// with a character the encoding cannot hold is rejected, not altered.
pub struct CsvSink<W: Write> {
    out: W,
    encoder: LineEncoder,
    bom: &'static [u8],
    header: bool,
    null_token: Option<String>,
    name: String,
    /// The text of each value, reused from row to row.
    fields: Vec<String>,
}

impl<W: Write> CsvSink<W> {
    pub fn new(out: W, options: &ConvertOptions, name: impl Into<String>) -> CsvSink<W> {
        CsvSink {
            out,
            encoder: LineEncoder::new(options),
            bom: options.encoding.bom(),
            header: true,
            null_token: options.null_token.clone(),
            name: name.into(),
            fields: Vec::new(),
        }
    }

    /// Do not write a header row.
    pub fn without_header(mut self) -> CsvSink<W> {
        self.header = false;
        self
    }

    pub fn into_inner(self) -> W {
        self.out
    }

    fn io(&self, e: std::io::Error) -> DataError {
        DataError::new(Location::file(&self.name), e.to_string())
    }
}

impl<W: Write> RecordSink for CsvSink<W> {
    fn begin(&mut self, schema: &Schema) -> Result<(), DataError> {
        self.out.write_all(self.bom).map_err(|e| self.io(e))?;
        // No columns (an empty input file): an empty file, not a line
        // holding one empty field (`""`).
        if self.header && !schema.fields.is_empty() {
            let names: Vec<&str> = schema.names().collect();
            match self
                .encoder
                .write_line(&names, &mut self.out)
                .map_err(|e| self.io(e))?
            {
                Ok(()) => {}
                Err(reason) => {
                    return Err(DataError::new(
                        Location::file(&self.name).with_row(1),
                        reason,
                    ));
                }
            }
        }
        Ok(())
    }

    fn write(&mut self, row: &DataRow) -> Result<Option<String>, DataError> {
        use std::fmt::Write as _;
        self.fields.resize_with(row.values.len(), String::new);
        for (f, v) in self.fields.iter_mut().zip(&row.values) {
            f.clear();
            match v {
                Value::Null if self.null_token.is_some() => {
                    f.push_str(self.null_token.as_deref().unwrap_or_default());
                }
                Value::Text(t) => f.push_str(t),
                v => {
                    let _ = write!(f, "{v}");
                }
            }
            if !v.is_null()
                && self
                    .null_token
                    .as_deref()
                    .is_some_and(|token| token == f.trim())
            {
                return Ok(Some(format!(
                    "field value collides with CSV NULL token: {f:?}"
                )));
            }
        }
        match self
            .encoder
            .write_line(&self.fields[..row.values.len()], &mut self.out)
            .map_err(|e| self.io(e))?
        {
            Ok(()) => Ok(None),
            Err(reason) => Ok(Some(reason)),
        }
    }

    fn finish(&mut self) -> Result<(), DataError> {
        self.out.flush().map_err(|e| self.io(e))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hoppin_encoding::TextEncoding;
    use std::io::Cursor;

    #[test]
    fn source_maps_rows_nulls_and_rejects() {
        let mut input = "店舗,金額\n東京,100\n大阪,NULL\n名古屋\n"
            .as_bytes()
            .to_vec();
        input.extend_from_slice(b"x,\xFF\n");
        let options = CsvOptions {
            encoding: Some(TextEncoding::Utf8),
            ..Default::default()
        };
        let reader = CsvReader::from_reader(Cursor::new(input), options).unwrap();
        let mut src = CsvSource::from_reader(reader, "売上.csv");
        assert_eq!(src.schema().names().collect::<Vec<_>>(), ["店舗", "金額"]);
        let mut items = Vec::new();
        while let Some(i) = src.next_item().unwrap() {
            items.push(i);
        }
        assert_eq!(
            items[1],
            Item::Row(DataRow {
                row: 3,
                values: vec![Value::Text("大阪".into()), Value::Null]
            })
        );
        let Item::Rejected(r) = &items[2] else {
            panic!("{items:?}")
        };
        assert_eq!(r.location.to_string(), "売上.csv, row 4");
        assert_eq!(items.len(), 4, "{items:?}");
        let Item::Rejected(r) = &items[3] else {
            panic!("{items:?}")
        };
        assert_eq!(r.location.to_string(), "売上.csv, row 5, column 金額");
    }

    #[test]
    fn sink_writes_cp932_and_rejects_unmappable() {
        let options = ConvertOptions {
            encoding: TextEncoding::ShiftJis,
            ..Default::default()
        };
        let mut sink = CsvSink::new(Vec::new(), &options, "out.csv");
        let schema = Schema::new(vec![Field::new("商品", DataType::String)]);
        sink.begin(&schema).unwrap();
        let ok = DataRow {
            row: 2,
            values: vec![Value::Text("寿司".into())],
        };
        let bad = DataRow {
            row: 3,
            values: vec![Value::Text("🍣".into())],
        };
        assert_eq!(sink.write(&ok).unwrap(), None);
        assert!(sink.write(&bad).unwrap().unwrap().contains("U+1F363"));
        sink.finish().unwrap();
        let out = sink.into_inner();
        assert_eq!(
            hoppin_encoding::decode_strict(&out, TextEncoding::ShiftJis).unwrap(),
            "商品\n寿司\n"
        );
    }
}
