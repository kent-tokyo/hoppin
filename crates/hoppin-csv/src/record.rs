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
    footer: bool,
    trailer: Option<String>,
    header_fields: Vec<String>,
    trim_columns: Vec<(String, String)>,
    trim_modes: Vec<Option<String>>,
    wrote_row: bool,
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
            footer: false,
            trailer: None,
            header_fields: Vec::new(),
            trim_columns: Vec::new(),
            trim_modes: Vec::new(),
            wrote_row: false,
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

    pub fn with_footer(mut self, footer: bool) -> CsvSink<W> {
        self.footer = footer;
        self
    }

    pub fn with_trailer(mut self, trailer: Option<String>) -> CsvSink<W> {
        self.trailer = trailer;
        self
    }

    pub fn with_trim_columns(mut self, columns: Vec<(String, String)>) -> CsvSink<W> {
        self.trim_columns = columns;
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
        self.header_fields = schema.names().map(str::to_owned).collect();
        self.trim_modes = vec![None; schema.fields.len()];
        for (column, mode) in &self.trim_columns {
            let matches: Vec<usize> = schema
                .fields
                .iter()
                .enumerate()
                .filter_map(|(i, field)| (&field.name == column).then_some(i))
                .collect();
            if matches.len() != 1 || !matches!(mode.as_str(), "left" | "right" | "both") {
                return Err(DataError::new(
                    Location::file(&self.name),
                    format!("trim column {column:?} must exist exactly once and have a valid mode"),
                ));
            }
            self.trim_modes[matches[0]] = Some(mode.clone());
        }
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
        for (index, (f, v)) in self.fields.iter_mut().zip(&row.values).enumerate() {
            f.clear();
            match v {
                Value::Null if self.null_token.is_some() => {
                    f.push_str(self.null_token.as_deref().unwrap_or_default());
                }
                Value::Text(t) => {
                    let trimmed = match self.trim_modes.get(index).and_then(Option::as_deref) {
                        Some("left") => t.trim_start_matches(hop_space),
                        Some("right") => t.trim_end_matches(hop_space),
                        Some("both") => t.trim_matches(hop_space),
                        _ => t,
                    };
                    // CSV's single empty field is quoted; Hop writes an empty field.
                    // Avoid silently changing that representation for trimmed values.
                    if trimmed.is_empty() && !t.is_empty() {
                        return Ok(Some(
                            "trimming produced an empty field whose quoting may differ from Hop"
                                .into(),
                        ));
                    }
                    f.push_str(trimmed);
                }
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
            Ok(()) => {
                self.wrote_row = true;
                Ok(None)
            }
            Err(reason) => Ok(Some(reason)),
        }
    }

    fn finish(&mut self) -> Result<(), DataError> {
        if self.footer && self.wrote_row && !self.header_fields.is_empty() {
            match self
                .encoder
                .write_line(&self.header_fields, &mut self.out)
                .map_err(|e| self.io(e))?
            {
                Ok(()) => {}
                Err(reason) => return Err(DataError::new(Location::file(&self.name), reason)),
            }
        }
        if let Some(trailer) = self
            .trailer
            .as_deref()
            .filter(|text| !text.trim().is_empty())
        {
            match self
                .encoder
                .write_raw(trailer, &mut self.out)
                .map_err(|e| self.io(e))?
            {
                Ok(()) => {}
                Err(reason) => return Err(DataError::new(Location::file(&self.name), reason)),
            }
        }
        self.out.flush().map_err(|e| self.io(e))
    }
}

/// Java Character.isWhitespace plus Hop's explicit ASCII controls.
fn hop_space(c: char) -> bool {
    matches!(c, '\u{0009}'..='\u{000D}' | '\u{001C}'..='\u{0020}' | '\u{1680}' | '\u{2000}'..='\u{2006}' | '\u{2008}'..='\u{200A}' | '\u{2028}' | '\u{2029}' | '\u{205F}' | '\u{3000}')
}

#[cfg(test)]
mod tests {
    use super::*;
    use hoppin_encoding::TextEncoding;
    use std::io::Cursor;

    #[test]
    fn footer_requires_a_data_row_and_trailer_is_literal() {
        let schema = Schema::new(vec![Field::new("code", DataType::String)]);
        let options = ConvertOptions::default();
        let mut empty = CsvSink::new(Vec::new(), &options, "empty")
            .with_footer(true)
            .with_trailer(Some("END".into()));
        empty.begin(&schema).unwrap();
        empty.finish().unwrap();
        assert_eq!(empty.into_inner(), b"code\nEND");
        let mut data = CsvSink::new(Vec::new(), &options, "data")
            .with_footer(true)
            .with_trailer(Some("END".into()));
        data.begin(&schema).unwrap();
        data.write(&DataRow {
            row: 1,
            values: vec![Value::Text("1".into())],
        })
        .unwrap();
        data.finish().unwrap();
        assert_eq!(data.into_inner(), b"code\n1\ncode\nEND");
    }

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
