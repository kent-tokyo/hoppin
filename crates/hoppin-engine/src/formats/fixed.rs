//! Fixed-width text: every field is a number of bytes in the file's
//! encoding, as in Japanese bank (Zengin) files and host system exports
//! (EBCDIC, packed and binary numbers: see [`super::ebcdic`]).

use std::fs::File;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;

use hoppin_core::data::{
    DataError, DataType, Field, Item, Location, RecordSource, Row, Schema, Value,
};
use hoppin_core::output::OutputFile;
use hoppin_encoding::{TextEncoding, decode_strict, encode_strict};

use super::ebcdic::{self, Page};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Align {
    #[default]
    Left,
    Right,
}

/// What the bytes of a field are. `scale`: implied decimal places.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Kind {
    #[default]
    Text,
    /// Double-byte characters without shift codes (Japanese EBCDIC).
    Dbcs,
    Zoned {
        scale: usize,
    },
    Packed {
        scale: usize,
    },
    Binary {
        scale: usize,
        signed: bool,
    },
    /// Digits with `+` or `-` as their own byte (from copybooks).
    Separate {
        scale: usize,
        leading: bool,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FixedField {
    /// `None`: filler, skipped on input and padded on output.
    pub name: Option<String>,
    /// In bytes.
    pub width: usize,
    pub align: Align,
    /// One ASCII byte; a space by default.
    pub pad: u8,
    /// Input: remove the padding (default true).
    pub trim: bool,
    /// Input only; outputs are always text.
    pub kind: Kind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadOptions {
    /// Empty when the layout comes from a copybook.
    pub fields: Vec<FixedField>,
    /// A COBOL copybook that describes the record.
    pub copybook: Option<String>,
    /// The record of the copybook to use.
    pub record: Option<String>,
    pub encoding: Option<String>,
    /// `false`: records follow each other without line breaks.
    pub lines: bool,
    /// Keep only records that start with this.
    pub starts_with: Option<String>,
    pub skip_header: u64,
    pub skip_footer: u64,
    /// Read a record shorter than the fields, missing fields as empty.
    pub allow_short: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WriteOptions {
    pub fields: Vec<FixedField>,
    pub encoding: Option<String>,
    /// `\r\n` by default, `\n`, or empty for none.
    pub line_ending: String,
}

pub(crate) const NEEDS_FIXED: &str =
    "EBCDIC files and packed or binary fields have no line breaks; set records = \"fixed\"";

/// Whether a line break byte could be data.
pub(crate) fn needs_fixed_records(fields: &[FixedField], encoding: Option<&str>) -> bool {
    encoding.and_then(ebcdic::page).is_some()
        || fields
            .iter()
            .any(|f| matches!(f.kind, Kind::Packed { .. } | Kind::Binary { .. }))
}

/// The encoding of a fixed-width file (UTF-8 when not set). UTF-16 is
/// refused: a byte width means nothing there.
pub(crate) fn encoding(name: Option<&str>) -> Result<TextEncoding, String> {
    let Some(name) = name else {
        return Ok(TextEncoding::Utf8);
    };
    if ebcdic::page(name).is_some() {
        return Err("`encoding`: EBCDIC files can be read, not written".into());
    }
    let e: TextEncoding = name.parse().map_err(|e| format!("`encoding`: {e}"))?;
    if !e.is_ascii_compatible() {
        return Err(format!(
            "`encoding`: fixed-width files cannot be {}",
            e.name()
        ));
    }
    Ok(e)
}

/// An input may also be EBCDIC.
#[derive(Debug, Clone, Copy)]
enum Codec {
    Text(TextEncoding),
    Ebcdic(Page),
}

impl Codec {
    fn name(&self) -> &'static str {
        match self {
            Codec::Text(e) => e.name(),
            Codec::Ebcdic(p) => p.name,
        }
    }
}

pub struct Source {
    name: String,
    reader: BufReader<File>,
    opts: ReadOptions,
    codec: Codec,
    schema: Schema,
    record: usize,
    /// 1-based number of the last record read.
    n: u64,
    /// Records held back so a footer is never handed out.
    held: std::collections::VecDeque<(u64, Vec<u8>)>,
}

impl Source {
    pub fn open(path: &Path, opts: &ReadOptions) -> Result<Source, String> {
        let codec = match opts.encoding.as_deref().and_then(ebcdic::page) {
            Some(page) => Codec::Ebcdic(page),
            None => Codec::Text(encoding(opts.encoding.as_deref())?),
        };
        let mut opts = opts.clone();
        if let Some(copybook) = &opts.copybook {
            opts.fields =
                super::copybook::load(copybook, opts.record.as_deref(), opts.encoding.as_deref())?;
        }
        if opts.lines && needs_fixed_records(&opts.fields, opts.encoding.as_deref()) {
            return Err(NEEDS_FIXED.into());
        }
        let file = File::open(path).map_err(|e| e.to_string())?;
        let mut reader = BufReader::new(file);
        if matches!(
            codec,
            Codec::Text(TextEncoding::Utf8 | TextEncoding::Utf8Bom)
        ) && reader
            .fill_buf()
            .map_err(|e| e.to_string())?
            .starts_with(b"\xEF\xBB\xBF")
        {
            reader.consume(3);
        }
        let schema = Schema::new(
            opts.fields
                .iter()
                .filter_map(|f| f.name.as_ref())
                .map(|n| Field::new(n.clone(), DataType::String))
                .collect(),
        );
        let mut source = Source {
            name: super::file_name(path),
            reader,
            record: opts.fields.iter().map(|f| f.width).sum(),
            opts,
            codec,
            schema,
            n: 0,
            held: Default::default(),
        };
        for _ in 0..source.opts.skip_header {
            if source.read_record().map_err(|e| e.to_string())?.is_none() {
                break;
            }
        }
        Ok(source)
    }

    fn fail(&self, row: u64, message: impl Into<String>) -> DataError {
        DataError::new(Location::file(&self.name).with_row(row), message)
    }

    fn read_record(&mut self) -> Result<Option<(u64, Vec<u8>)>, DataError> {
        let mut record = Vec::with_capacity(self.record + 2);
        if self.opts.lines {
            // A line far longer than a record means the file has no line
            // breaks; stop before reading all of it into memory.
            let limit = self.record as u64 * 2 + 4096;
            let n = (&mut self.reader)
                .take(limit)
                .read_until(b'\n', &mut record)
                .map_err(|e| self.fail(self.n + 1, e.to_string()))?;
            if n == 0 {
                return Ok(None);
            }
            if record.last() == Some(&b'\n') {
                record.pop();
                if record.last() == Some(&b'\r') {
                    record.pop();
                }
            } else if n as u64 == limit {
                return Err(self.fail(
                    self.n + 1,
                    format!(
                        "the line is much longer than a record ({} bytes); for a file without line breaks set records = \"fixed\"",
                        self.record
                    ),
                ));
            }
            // The end-of-file mark of old systems.
            if record == [0x1A] {
                return Ok(None);
            }
        } else {
            (&mut self.reader)
                .take(self.record as u64)
                .read_to_end(&mut record)
                .map_err(|e| self.fail(self.n + 1, e.to_string()))?;
            let mark = matches!(self.codec, Codec::Text(_))
                && self.record > 1
                && record == [0x1A]
                && !needs_fixed_records(&self.opts.fields, None);
            if record.is_empty() || mark {
                return Ok(None);
            }
        }
        self.n += 1;
        Ok(Some((self.n, record)))
    }

    fn values(&self, row: u64, record: &[u8]) -> Result<Vec<Value>, DataError> {
        if record.len() > self.record || (record.len() < self.record && !self.opts.allow_short) {
            return Err(self.fail(
                row,
                format!(
                    "the record is {} bytes but the fields add up to {}{}",
                    record.len(),
                    self.record,
                    if record.len() < self.record {
                        " (allow-short = true reads short records)"
                    } else {
                        ""
                    }
                ),
            ));
        }
        let mut at = 0;
        let mut values = Vec::with_capacity(self.schema.fields.len());
        for f in &self.opts.fields {
            let from = at.min(record.len());
            at += f.width;
            let Some(name) = &f.name else { continue };
            let bytes = &record[from..at.min(record.len())];
            let fail = |what: String| {
                DataError::new(
                    Location::file(&self.name).with_row(row).with_column(name),
                    format!("bytes {}-{} {what}", from + 1, at),
                )
            };
            // A short record leaves a number out; it is never read in part.
            if !matches!(f.kind, Kind::Text | Kind::Dbcs) {
                if bytes.is_empty() {
                    values.push(Value::Null);
                    continue;
                }
                if bytes.len() < f.width {
                    return Err(fail("end before the number does".into()));
                }
            }
            let ebcdic = matches!(self.codec, Codec::Ebcdic(_));
            let number = match f.kind {
                Kind::Text | Kind::Dbcs => None,
                Kind::Zoned { scale } => Some(("zoned", ebcdic::zoned(bytes, ebcdic, scale))),
                Kind::Packed { scale } => Some(("packed", ebcdic::packed(bytes, scale).map(Some))),
                Kind::Binary { scale, signed } => {
                    Some(("binary", ebcdic::binary(bytes, signed, scale).map(Some)))
                }
                Kind::Separate { scale, leading } => {
                    Some(("signed", ebcdic::separate(bytes, ebcdic, leading, scale)))
                }
            };
            if let Some((kind, number)) = number {
                let Some(number) = number else {
                    let hex: String = bytes.iter().map(|b| format!("{b:02X}")).collect();
                    return Err(fail(format!(
                        "(hex {hex}) are not a {kind} decimal; check the widths and `type`"
                    )));
                };
                values.push(number.map_or(Value::Null, Value::Text));
                continue;
            }
            let decoded = match (self.codec, f.kind) {
                (Codec::Ebcdic(p), Kind::Dbcs) => p.decode_dbcs(bytes),
                (Codec::Ebcdic(p), _) => p.decode(bytes),
                (Codec::Text(e), _) => decode_strict(bytes, e).ok(),
            };
            let mut text = decoded.ok_or_else(|| {
                fail(format!(
                    "are not {} text; check `encoding` and the widths (a width must not cut a character in two)",
                    self.codec.name()
                ))
            })?;
            if f.trim {
                let pad = f.pad as char;
                // A full-width space pads Japanese text.
                // Host records may be filled with zero bytes.
                let is_pad =
                    |c: char| c == pad || c == ' ' || c == '\u{3000}' || (ebcdic && c == '\0');
                text = match f.align {
                    Align::Left => text.trim_end_matches(is_pad).to_string(),
                    Align::Right => {
                        let t = text.trim_start_matches(' ');
                        // Zeros that pad a number; the last one stays.
                        if pad == '0' {
                            let (sign, digits) = match t.strip_prefix('-') {
                                Some(d) => ("-", d),
                                None => ("", t),
                            };
                            let cut = digits.trim_start_matches('0');
                            let cut = if cut.is_empty() || cut.starts_with('.') {
                                format!("0{cut}")
                            } else {
                                cut.to_string()
                            };
                            if digits.is_empty() {
                                String::new()
                            } else {
                                format!("{sign}{cut}")
                            }
                        } else {
                            t.trim_start_matches(is_pad).to_string()
                        }
                    }
                };
            }
            values.push(if text.is_empty() {
                Value::Null
            } else {
                Value::Text(text)
            });
        }
        Ok(values)
    }
}

impl RecordSource for Source {
    fn schema(&self) -> &Schema {
        &self.schema
    }

    fn next_item(&mut self) -> Result<Option<Item>, DataError> {
        loop {
            while self.held.len() <= self.opts.skip_footer as usize {
                match self.read_record()? {
                    Some(r) => self.held.push_back(r),
                    None => return Ok(None),
                }
            }
            let (row, record) = self.held.pop_front().expect("held");
            if let Some(prefix) = &self.opts.starts_with {
                let prefix = match self.codec {
                    Codec::Text(e) => encode_strict(prefix, e)
                        .map_err(|e| self.fail(row, format!("`starts-with`: {e}")))?,
                    Codec::Ebcdic(p) => p.encode(prefix).ok_or_else(|| {
                        self.fail(row, "`starts-with` takes single-byte characters")
                    })?,
                };
                if !record.starts_with(&prefix) {
                    continue;
                }
            }
            let values = self.values(row, &record)?;
            return Ok(Some(Item::Row(Row { row, values })));
        }
    }

    fn name(&self) -> String {
        self.name.clone()
    }
}

pub struct Writer {
    file: Option<OutputFile>,
    opts: WriteOptions,
    encoding: TextEncoding,
    /// For each field, the row column it takes.
    from: Vec<Option<usize>>,
    n: u64,
}

impl Writer {
    pub fn new(file: OutputFile, opts: WriteOptions) -> Result<Writer, String> {
        Ok(Writer {
            file: Some(file),
            encoding: encoding(opts.encoding.as_deref())?,
            opts,
            from: Vec::new(),
            n: 0,
        })
    }
}

impl super::Writer for Writer {
    fn begin(&mut self, schema: &Schema) -> Result<(), String> {
        self.from = self
            .opts
            .fields
            .iter()
            .map(|f| match &f.name {
                None => Ok(None),
                Some(n) => schema.index_of(n).map(Some).ok_or_else(|| {
                    format!(
                        "the rows have no column `{n}`; they have: {}",
                        schema.names().collect::<Vec<_>>().join(", ")
                    )
                }),
            })
            .collect::<Result<_, _>>()?;
        if self.encoding == TextEncoding::Utf8Bom
            && let Some(f) = &mut self.file
        {
            f.write_all(b"\xEF\xBB\xBF").map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    fn write(&mut self, row: &Row) -> Result<(), String> {
        self.n += 1;
        let mut record = Vec::new();
        for (f, from) in self.opts.fields.iter().zip(&self.from) {
            let text = match from {
                Some(i) => row.values[*i].to_string(),
                None => String::new(),
            };
            let name = f.name.as_deref().unwrap_or("");
            let at = |e: String| format!("row {}, column `{name}`: {e}", self.n);
            if text.contains(['\r', '\n']) {
                return Err(at("the value has a line break".into()));
            }
            let bytes = encode_strict(&text, self.encoding).map_err(|e| at(e.to_string()))?;
            if bytes.len() > f.width {
                return Err(at(format!(
                    "`{text}` is {} bytes but the field is {} wide; it is never cut off",
                    bytes.len(),
                    f.width
                )));
            }
            let fill = f.width - bytes.len();
            // A null is all padding; zeros go after the minus sign.
            match f.align {
                Align::Left => {
                    record.extend_from_slice(&bytes);
                    record.extend(std::iter::repeat_n(f.pad, fill));
                }
                Align::Right => {
                    let sign = usize::from(f.pad == b'0' && bytes.first() == Some(&b'-'));
                    record.extend_from_slice(&bytes[..sign]);
                    record.extend(std::iter::repeat_n(f.pad, fill));
                    record.extend_from_slice(&bytes[sign..]);
                }
            }
        }
        record.extend_from_slice(self.opts.line_ending.as_bytes());
        self.file
            .as_mut()
            .expect("open")
            .write_all(&record)
            .map_err(|e| e.to_string())
    }

    fn finish(&mut self) -> Result<(), String> {
        self.file
            .as_mut()
            .expect("open")
            .flush()
            .map_err(|e| e.to_string())
    }

    fn take_file(&mut self) -> Option<OutputFile> {
        self.file.take()
    }
}
