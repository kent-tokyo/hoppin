//! [`RecordSource`] / [`RecordSink`] adapters, so CSV files plug into
//! `hoppin-engine` pipelines.

use crate::structure::{StructureRules, StructuredReader, StructuredRow, is_total};
use std::io::Write;
use std::path::Path;

use hoppin_core::data::{
    DataError, DataType, Field, Item, Location, RecordSink, RecordSource, Rejected, Row as DataRow,
    Schema, Unbuilt, Value,
};

use crate::write::{ConvertOptions, LineEncoder};
use crate::{BadReason, CsvOptions, CsvReader, Record, RecordWindow, Row};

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
            Row::Good(rec) => Item::Row(data_row(rec, self.reader.options())),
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

    fn next_unbuilt(&mut self) -> Option<Unbuilt> {
        let raw = self.reader.take_rows()?;
        let options = self.reader.options().clone();
        let name = self.name.clone();
        Some(Unbuilt {
            rows: raw.len(),
            build: Box::new(move || {
                let records = raw
                    .into_records()
                    .map_err(|e| DataError::new(Location::file(&name), e.to_string()))?;
                Ok(records
                    .into_iter()
                    .map(|rec| Item::Row(data_row(rec, &options)))
                    .collect())
            }),
        })
    }

    fn name(&self) -> String {
        self.name.clone()
    }
}

/// A report-style file read by its layout (see [`crate::structure`]). Title
/// lines, repeated headers and notes are not rows; total rows are, unless
/// `skip_totals` is set.
pub struct StructuredSource {
    reader: StructuredReader,
    options: CsvOptions,
    schema: Schema,
    name: String,
    skip_totals: bool,
}

impl StructuredSource {
    pub fn open(
        path: &Path,
        options: CsvOptions,
        rules: Option<StructureRules>,
        header_join: Option<&str>,
        skip_totals: bool,
    ) -> Result<StructuredSource, DataError> {
        let name = path.to_string_lossy().into_owned();
        let err = |e: std::io::Error| DataError::new(Location::file(&name), e.to_string());
        let mut reader = StructuredReader::open(path, options.clone(), rules).map_err(err)?;
        if let Some(join) = header_join {
            let mut rules = reader.rules().clone();
            rules.header_join = join.to_string();
            reader = StructuredReader::open(path, options.clone(), Some(rules)).map_err(err)?;
        }
        let schema = Schema::new(
            reader
                .headers()
                .iter()
                .map(|h| Field::new(h.clone(), DataType::String))
                .collect(),
        );
        Ok(StructuredSource {
            reader,
            options,
            schema,
            name,
            skip_totals,
        })
    }
}

impl RecordSource for StructuredSource {
    fn schema(&self) -> &Schema {
        &self.schema
    }

    fn next_item(&mut self) -> Result<Option<Item>, DataError> {
        loop {
            let row = self
                .reader
                .next_row()
                .map_err(|e| DataError::new(Location::file(&self.name), e.to_string()))?;
            return Ok(Some(match row {
                None => return Ok(None),
                Some(StructuredRow::Excluded { .. }) => continue,
                Some(StructuredRow::Data { fields, .. })
                    if self.skip_totals && is_total(&fields, &self.options) =>
                {
                    continue;
                }
                Some(StructuredRow::Data { line, fields }) => {
                    Item::Row(data_row(Record { line, fields }, &self.options))
                }
                Some(StructuredRow::Invalid {
                    line,
                    reason,
                    fields,
                }) => Item::Rejected(Rejected {
                    location: Location::file(&self.name).with_row(line),
                    reason: reason.to_string(),
                    raw: fields,
                }),
            }));
        }
    }

    fn name(&self) -> String {
        self.name.clone()
    }
}

fn data_row(rec: Record, options: &CsvOptions) -> DataRow {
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
    DataRow {
        row: rec.line,
        values,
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
    header_when_empty: bool,
    null_tokens: Vec<(String, String)>,
    resolved_nulls: Vec<Option<String>>,
    null_token: Option<String>,
    name: String,
    /// The text of each value, reused from row to row.
    fields: Vec<String>,
    /// The encoded Hop-format line, reused likewise.
    line: Vec<u8>,
}

impl<W: Write> CsvSink<W> {
    /// How to turn rows into the same lines as this sink, after `begin`, on
    /// another thread: the bytes go back in with [`CsvSink::append`].
    pub fn lines(&self) -> CsvLines {
        CsvLines {
            options: self.encoder.options().clone(),
            trim_modes: self.trim_modes.clone(),
            hop_format: self.hop_format,
            hop_fix_disabled: self.hop_fix_disabled,
            safe_csv: self.safe_csv,
            string_types: self.string_types.clone(),
            resolved_nulls: self.resolved_nulls.clone(),
            name: self.name.clone(),
        }
    }

    /// Writes the lines of at least one row, made by [`CsvSink::lines`].
    pub fn append(&mut self, lines: &[u8]) -> Result<(), DataError> {
        self.header_before_rows()?;
        self.out.write_all(lines).map_err(|e| self.io(e))?;
        self.wrote_row = true;
        Ok(())
    }

    /// In Hop format the header is written with the first row.
    fn header_before_rows(&mut self) -> Result<(), DataError> {
        if !self.hop_format || !self.header || self.header_written || self.header_fields.is_empty()
        {
            return Ok(());
        }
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
            Ok(()) => {
                self.header_written = true;
                Ok(())
            }
            Err(reason) => Err(DataError::new(Location::file(&self.name), reason)),
        }
    }
}

/// See [`CsvSink::lines`].
pub struct CsvLines {
    options: ConvertOptions,
    trim_modes: Vec<Option<String>>,
    hop_format: bool,
    hop_fix_disabled: bool,
    safe_csv: bool,
    string_types: Vec<bool>,
    resolved_nulls: Vec<Option<String>>,
    name: String,
}

impl CsvLines {
    /// A sink without a header that keeps its lines in memory.
    pub fn sink(self) -> CsvSink<Vec<u8>> {
        let mut sink = CsvSink::new(Vec::new(), &self.options, self.name)
            .without_header()
            .with_hop_format(self.hop_format, self.hop_fix_disabled, self.safe_csv);
        sink.trim_modes = self.trim_modes;
        sink.string_types = self.string_types;
        sink.resolved_nulls = self.resolved_nulls;
        sink
    }
}

impl CsvSink<Vec<u8>> {
    /// The lines written since the last call.
    pub fn take_lines(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.out)
    }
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
            header_when_empty: false,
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

    /// In Hop format the header waits for the first row; write it at the end
    /// even without one.
    pub fn with_header_when_empty(mut self, enabled: bool) -> CsvSink<W> {
        self.header_when_empty = enabled;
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
            self.header_before_rows()?;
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
        if self.hop_format
            && self.header
            && self.header_when_empty
            && !self.header_written
            && !self.header_fields.is_empty()
        {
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
#[path = "../tests/unit/record_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "../tests/unit/record_push_int_tests.rs"]
mod push_int_tests;
