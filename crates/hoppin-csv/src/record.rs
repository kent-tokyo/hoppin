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
                let nulls = !options.null_values.is_empty();
                let values = rec
                    .fields
                    .into_iter()
                    .map(|f| {
                        if nulls && options.is_null(&f) {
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
    hop_format: bool,
    hop_fix_disabled: bool,
    safe_csv: bool,
    string_types: Vec<bool>,
    header_written: bool,
    null_tokens: Vec<(String, String)>,
    resolved_nulls: Vec<Option<String>>,
    null_token: Option<String>,
    name: String,
    /// The text of each value, reused from row to row.
    fields: Vec<String>,
    /// The encoded Hop-format line, reused likewise.
    line: Vec<u8>,
}

/// Appends `v` in decimal, as `{v}` formats it, without the formatter.
fn push_int(out: &mut String, v: i64) {
    let mut digits = [0u8; 20];
    let mut n = v.unsigned_abs();
    let mut start = digits.len();
    loop {
        start -= 1;
        digits[start] = b'0' + (n % 10) as u8;
        n /= 10;
        if n == 0 {
            break;
        }
    }
    if v < 0 {
        out.push('-');
    }
    out.extend(digits[start..].iter().map(|&b| char::from(b)));
}

/// A floating-point number as Apache Hop writes a Number without a format
/// mask (`####0.0#########`): the shortest digits that read back as the
/// number, rounded half-even to one to ten decimals. So `7` is `7.0` and
/// `0.1 + 0.2` is `0.3`.
fn push_hop_number(out: &mut String, x: f64) {
    let shortest = x.to_string();
    let (negative, digits) = match shortest.strip_prefix('-') {
        Some(d) => (true, d),
        None => (false, shortest.as_str()),
    };
    let (int, frac) = digits.split_once('.').unwrap_or((digits, ""));
    let mut number: Vec<u8> = int.bytes().chain(frac.bytes().take(10)).collect();
    let rest = frac.get(10..).unwrap_or("").as_bytes();
    let half = rest.first() == Some(&b'5') && rest[1..].iter().all(|&d| d == b'0');
    let odd = number.last().is_some_and(|d| (d - b'0') % 2 == 1);
    if (rest.first() >= Some(&b'5') && !half) || (half && odd) {
        let mut i = number.len();
        loop {
            if i == 0 {
                number.insert(0, b'1');
                break;
            }
            i -= 1;
            if number[i] == b'9' {
                number[i] = b'0';
            } else {
                number[i] += 1;
                break;
            }
        }
    }
    let decimals = frac.len().min(10);
    let point = number.len() - decimals;
    let (int, frac) = number.split_at(point);
    let frac_end = frac.iter().rposition(|&d| d != b'0').map_or(0, |i| i + 1);
    if negative {
        out.push('-');
    }
    out.extend(int.iter().map(|&d| char::from(d)));
    out.push('.');
    if frac_end == 0 {
        out.push('0');
    }
    out.extend(frac[..frac_end].iter().map(|&d| char::from(d)));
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
            hop_format: false,
            hop_fix_disabled: false,
            safe_csv: false,
            string_types: Vec::new(),
            header_written: false,
            null_tokens: Vec::new(),
            resolved_nulls: Vec::new(),
            null_token: options.null_token.clone(),
            name: name.into(),
            fields: Vec::new(),
            line: Vec::new(),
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

    pub fn with_hop_format(
        mut self,
        enabled: bool,
        fix_disabled: bool,
        safe_csv: bool,
    ) -> CsvSink<W> {
        self.hop_format = enabled;
        self.hop_fix_disabled = fix_disabled;
        self.safe_csv = safe_csv;
        self
    }

    pub fn with_null_tokens(mut self, tokens: Vec<(String, String)>) -> CsvSink<W> {
        self.null_tokens = tokens;
        self
    }

    pub fn get_mut(&mut self) -> &mut W {
        &mut self.out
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
        self.string_types = schema
            .fields
            .iter()
            .map(|field| field.ty == DataType::String)
            .collect();
        self.resolved_nulls = vec![None; schema.fields.len()];
        for (column, token) in &self.null_tokens {
            let positions: Vec<_> = schema
                .fields
                .iter()
                .enumerate()
                .filter_map(|(i, field)| (&field.name == column).then_some(i))
                .collect();
            if positions.len() != 1 || token.is_empty() {
                return Err(DataError::new(
                    Location::file(&self.name),
                    format!(
                        "null token column {column:?} must exist exactly once and have a valid token"
                    ),
                ));
            }
            self.resolved_nulls[positions[0]] = Some(token.clone());
        }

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
        if self.header && !self.hop_format && !schema.fields.is_empty() {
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
            let null_token = self
                .resolved_nulls
                .get(index)
                .and_then(Option::as_deref)
                .or(self.null_token.as_deref());
            match v {
                Value::Null if null_token.is_some() => {
                    f.push_str(null_token.unwrap_or_default());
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
                    if !self.hop_format && trimmed.is_empty() && !t.is_empty() {
                        return Ok(Some(
                            "trimming produced an empty field whose quoting may differ from Hop"
                                .into(),
                        ));
                    }
                    f.push_str(trimmed);
                }
                // The common types skip a level of formatting.
                Value::Float(x) if self.hop_format && x.is_finite() => push_hop_number(f, *x),
                Value::Decimal(d) => f.push_str(d),
                Value::Int(i) => push_int(f, *i),
                Value::Bool(b) if self.hop_format => f.push(if *b { 'Y' } else { 'N' }),
                v => {
                    let _ = write!(f, "{v}");
                }
            }
            if !v.is_null()
                && null_token.is_some_and(|token| {
                    token == f.as_str() || (token.trim() == token && token == f.trim())
                })
            {
                return Ok(Some(format!(
                    "field value collides with CSV NULL token: {f:?}"
                )));
            }
        }
        if self.hop_format {
            if let Err(reason) = self.encoder.encode_hop_line(
                &self.fields[..row.values.len()],
                &self.string_types,
                false,
                self.hop_fix_disabled,
                self.safe_csv,
                &mut self.line,
            ) {
                return Ok(Some(reason));
            }
            if self.header && !self.header_written && !self.header_fields.is_empty() {
                match self
                    .encoder
                    .write_hop_line(
                        &self.header_fields,
                        &self.string_types,
                        true,
                        self.hop_fix_disabled,
                        self.safe_csv,
                        &mut self.out,
                    )
                    .map_err(|e| self.io(e))?
                {
                    Ok(()) => self.header_written = true,
                    Err(reason) => return Err(DataError::new(Location::file(&self.name), reason)),
                }
            }
            self.out.write_all(&self.line).map_err(|e| self.io(e))?;
            self.wrote_row = true;
            return Ok(None);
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
            let result = if self.hop_format {
                self.encoder.write_hop_line(
                    &self.header_fields,
                    &self.string_types,
                    true,
                    self.hop_fix_disabled,
                    self.safe_csv,
                    &mut self.out,
                )
            } else {
                self.encoder.write_line(&self.header_fields, &mut self.out)
            };
            match result.map_err(|e| self.io(e))? {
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

    #[test]
    fn hop_numbers_as_hop_writes_them() {
        // Written by Apache Hop 2.20 for these values.
        for (x, want) in [
            (7.0, "7.0"),
            (0.1 + 0.2, "0.3"),
            (1.0 / 3.0, "0.3333333333"),
            (100.0 / 3.0, "33.3333333333"),
            (1234567.891, "1234567.891"),
            (12345678901234.56, "12345678901234.56"),
            (0.000001 / 1000.0, "0.000000001"),
            (0.000001 * 0.000001, "0.0"),
            (-0.995000000000001, "-0.995"),
            (999999.99999999999, "1000000.0"),
            (1e15, "1000000000000000.0"),
        ] {
            let mut out = String::new();
            push_hop_number(&mut out, x);
            assert_eq!(out, want, "{x}");
        }
    }
    use std::io::Cursor;

    #[test]
    fn hop_format_preserves_field_types_empty_values_and_markers() {
        let options = ConvertOptions {
            quote_all: true,
            ..Default::default()
        };
        let schema = Schema::new(vec![
            Field::new("s", DataType::String),
            Field::new("n", DataType::Integer),
            Field::new("empty", DataType::String),
            Field::new("null", DataType::String),
            Field::new("mark", DataType::String),
        ]);
        let mut sink = CsvSink::new(Vec::new(), &options, "out")
            .with_hop_format(true, true, false)
            .with_null_tokens(vec![("mark".into(), "NULL".into())]);
        sink.begin(&schema).unwrap();
        sink.write(&DataRow {
            row: 1,
            values: vec![
                Value::Text("a,b".into()),
                Value::Int(42),
                Value::Text("".into()),
                Value::Null,
                Value::Null,
            ],
        })
        .unwrap()
        .unwrap_or_default();
        sink.finish().unwrap();
        assert_eq!(
            sink.into_inner(),
            b"\"s\",n,\"empty\",\"null\",\"mark\"\n\"a,b\",42,,,\"NULL\"\n"
        );
    }

    #[test]
    fn hop_format_preserves_fix_flag_newlines_and_escaping() {
        let schema = Schema::new(vec![Field::new("name", DataType::String)]);
        let values = [
            ("a,b", "\"a,b\"\n"),
            ("a\"b", "\"a\"\"b\"\n"),
            ("a\nb", "a\nb\n"),
            ("", "\n"),
        ];
        for (input, expected) in values {
            let mut sink = CsvSink::new(Vec::new(), &ConvertOptions::default(), "out")
                .without_header()
                .with_hop_format(true, false, false);
            sink.begin(&schema).unwrap();
            assert!(
                sink.write(&DataRow {
                    row: 1,
                    values: vec![Value::Text(input.into())]
                })
                .unwrap()
                .is_none()
            );
            sink.finish().unwrap();
            assert_eq!(sink.into_inner(), expected.as_bytes(), "{input:?}");
        }
        let mut disabled = CsvSink::new(Vec::new(), &ConvertOptions::default(), "out")
            .without_header()
            .with_hop_format(true, true, false);
        disabled.begin(&schema).unwrap();
        disabled
            .write(&DataRow {
                row: 1,
                values: vec![Value::Text("a,b".into())],
            })
            .unwrap();
        disabled.finish().unwrap();
        assert_eq!(disabled.into_inner(), b"a,b\n");
    }

    #[test]
    fn hop_format_delays_header_and_supports_empty_trim_and_no_terminator() {
        let options = ConvertOptions {
            line_ending: Some("none".into()),
            ..Default::default()
        };
        let schema = Schema::new(vec![Field::new("code", DataType::String)]);
        let mut empty = CsvSink::new(Vec::new(), &options, "out")
            .with_hop_format(true, true, false)
            .with_footer(true)
            .with_trailer(Some("END".into()));
        empty.begin(&schema).unwrap();
        empty.finish().unwrap();
        assert_eq!(empty.into_inner(), b"END");
        let mut data = CsvSink::new(Vec::new(), &options, "out")
            .without_header()
            .with_hop_format(true, true, false)
            .with_trim_columns(vec![("code".into(), "both".into())]);
        data.begin(&schema).unwrap();
        assert!(
            data.write(&DataRow {
                row: 1,
                values: vec![Value::Text("   ".into())]
            })
            .unwrap()
            .is_none()
        );
        data.finish().unwrap();
        assert_eq!(data.into_inner(), b"");
        let mut nul = CsvSink::new(Vec::new(), &options, "out")
            .without_header()
            .with_hop_format(true, true, false);
        nul.begin(&schema).unwrap();
        nul.write(&DataRow {
            row: 1,
            values: vec![Value::Text("a\0b".into())],
        })
        .unwrap();
        nul.finish().unwrap();
        assert_eq!(nul.into_inner(), b"a\0b");
    }

    #[test]
    fn hop_safe_csv_rejects_ambiguous_rows_without_writing_them() {
        let schema = Schema::new(vec![Field::new("code", DataType::String)]);
        for input in ["a,b", "a\nb", "a\"b", ""] {
            let mut sink = CsvSink::new(Vec::new(), &ConvertOptions::default(), "out")
                .with_hop_format(true, true, true);
            sink.begin(&schema).unwrap();
            assert!(
                sink.write(&DataRow {
                    row: 1,
                    values: vec![Value::Text(input.into())]
                })
                .unwrap()
                .is_some(),
                "{input:?}"
            );
            sink.finish().unwrap();
            assert!(sink.into_inner().is_empty(), "{input:?}");
        }
    }

    #[test]
    fn hop_supports_distinct_null_tokens_and_refuses_literal_collisions() {
        let schema = Schema::new(vec![
            Field::new("first", DataType::String),
            Field::new("second", DataType::String),
        ]);
        let opts = ConvertOptions {
            quote_all: true,
            ..Default::default()
        };
        let markers = vec![
            ("first".into(), "NULL-A".into()),
            ("second".into(), " B ".into()),
        ];
        let mut sink = CsvSink::new(Vec::new(), &opts, "out")
            .with_hop_format(true, false, false)
            .with_null_tokens(markers.clone());
        sink.begin(&schema).unwrap();
        assert!(
            sink.write(&DataRow {
                row: 1,
                values: vec![Value::Null, Value::Null]
            })
            .unwrap()
            .is_none()
        );
        sink.finish().unwrap();
        assert_eq!(
            sink.into_inner(),
            b"\"first\",\"second\"\n\"NULL-A\",\" B \"\n"
        );
        let mut collision = CsvSink::new(Vec::new(), &opts, "out")
            .with_hop_format(true, false, false)
            .with_null_tokens(markers);
        collision.begin(&schema).unwrap();
        assert!(
            collision
                .write(&DataRow {
                    row: 1,
                    values: vec![Value::Text("ok".into()), Value::Text(" B ".into())]
                })
                .unwrap()
                .is_some()
        );
        collision.finish().unwrap();
        assert!(collision.into_inner().is_empty());
    }

    #[test]
    fn hop_no_separator_concatenates_fields_but_safe_mode_refuses_it() {
        let schema = Schema::new(vec![
            Field::new("a", DataType::String),
            Field::new("b", DataType::String),
        ]);
        let opts = ConvertOptions {
            delimiter: 0,
            quote: 0,
            ..Default::default()
        };
        let row = DataRow {
            row: 1,
            values: vec![Value::Text("x".into()), Value::Text("y".into())],
        };
        let mut sink = CsvSink::new(Vec::new(), &opts, "out").with_hop_format(true, true, false);
        sink.begin(&schema).unwrap();
        sink.write(&row).unwrap();
        sink.finish().unwrap();
        assert_eq!(sink.into_inner(), b"ab\nxy\n");
        let mut safe = CsvSink::new(Vec::new(), &opts, "out").with_hop_format(true, true, true);
        safe.begin(&schema).unwrap();
        assert!(safe.write(&row).unwrap().is_some());
        safe.finish().unwrap();
        assert!(safe.into_inner().is_empty());
    }

    #[test]
    fn hop_safe_csv_accepts_quoted_newlines_and_rejects_unsafe_headers() {
        let options = ConvertOptions {
            quote_all: true,
            ..Default::default()
        };
        let schema = Schema::new(vec![Field::new("code", DataType::String)]);
        let mut sink = CsvSink::new(Vec::new(), &options, "out").with_hop_format(true, true, true);
        sink.begin(&schema).unwrap();
        assert!(
            sink.write(&DataRow {
                row: 1,
                values: vec![Value::Text("a\nb".into())]
            })
            .unwrap()
            .is_none()
        );
        sink.finish().unwrap();
        assert_eq!(sink.into_inner(), b"\"code\"\n\"a\nb\"\n");
        let schema = Schema::new(vec![Field::new("a\"b", DataType::String)]);
        let mut bad = CsvSink::new(Vec::new(), &options, "out").with_hop_format(true, true, true);
        bad.begin(&schema).unwrap();
        assert!(
            bad.write(&DataRow {
                row: 1,
                values: vec![Value::Text("x".into())]
            })
            .is_err()
        );
        assert!(bad.into_inner().is_empty());
    }

    #[test]
    fn hop_safe_csv_rejects_utf16_byte_level_quoting() {
        for encoding in [TextEncoding::Utf16Le, TextEncoding::Utf16Be] {
            let options = ConvertOptions {
                encoding,
                ..Default::default()
            };
            let schema = Schema::new(vec![Field::new("code", DataType::String)]);
            let mut sink =
                CsvSink::new(Vec::new(), &options, "out").with_hop_format(true, false, true);
            sink.begin(&schema).unwrap();
            assert!(
                sink.write(&DataRow {
                    row: 1,
                    values: vec![Value::Text("A".into())]
                })
                .unwrap()
                .is_some()
            );
        }
    }

    #[test]
    fn hop_multibyte_enclosure_uses_encoded_bytes_and_safe_mode_refuses_ambiguity() {
        let options = ConvertOptions {
            encoding: TextEncoding::ShiftJis,
            quote: b'@',
            ..Default::default()
        };
        let schema = Schema::new(vec![Field::new("code", DataType::String)]);
        let mut sink = CsvSink::new(Vec::new(), &options, "out")
            .without_header()
            .with_hop_format(true, false, false);
        sink.begin(&schema).unwrap();
        sink.write(&DataRow {
            row: 1,
            values: vec![Value::Text("僉".into())],
        })
        .unwrap();
        sink.finish().unwrap();
        assert_eq!(sink.into_inner(), [0x40, 0x99, 0x40, 0x40, 0x40, 0x0a]);
        let mut safe = CsvSink::new(Vec::new(), &options, "out")
            .without_header()
            .with_hop_format(true, false, true);
        safe.begin(&schema).unwrap();
        assert!(
            safe.write(&DataRow {
                row: 1,
                values: vec![Value::Text("僉".into())]
            })
            .unwrap()
            .is_some()
        );
        safe.finish().unwrap();
        assert!(safe.into_inner().is_empty());
    }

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

#[cfg(test)]
mod push_int_tests {
    use super::push_int;

    #[test]
    fn matches_display() {
        for v in [0, 1, -1, 9, 10, -10, 12345, i64::MAX, i64::MIN] {
            let mut s = String::new();
            push_int(&mut s, v);
            assert_eq!(s, v.to_string());
        }
    }
}
