//! Re-encoding a CSV stream (`hoppin convert`), with unmappable rows and
//! isolated rows written to a reject file instead of being dropped.

use std::borrow::Cow;
use std::cell::{OnceCell, RefCell};
use std::io::{self, Write};
use std::rc::Rc;

use hoppin_encoding::normalize::cp932_compat;
use hoppin_encoding::{TextEncoding, encode_strict};

use crate::CsvReader;
use crate::structure::{StructuredReader, StructuredRow};

/// Output settings for [`convert`].
#[derive(Debug, Clone)]
pub struct ConvertOptions {
    pub encoding: TextEncoding,
    pub delimiter: u8,
    /// Replace `〜` `−` ... with the CP932 look-alikes before encoding
    /// (only used when writing CP932).
    pub cp932_compat: bool,
    /// Line ending: `\n` (default) or `\r\n`.
    pub crlf: bool,
    /// Optional CSV record terminator override: LF, CRLF or CR.
    pub line_ending: Option<String>,
    /// ASCII enclosure byte, or 0 to write without quoting.
    pub quote: u8,
    pub quote_all: bool,
    pub null_token: Option<String>,
}

impl Default for ConvertOptions {
    fn default() -> Self {
        ConvertOptions {
            encoding: TextEncoding::Utf8,
            delimiter: b',',
            cp932_compat: false,
            crlf: false,
            line_ending: None,
            quote: b'"',
            quote_all: false,
            null_token: None,
        }
    }
}

/// A buffer the CSV writer serializes one record into.
#[derive(Default, Clone)]
struct SharedBuf(Rc<RefCell<Vec<u8>>>);

impl Write for SharedBuf {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.borrow_mut().extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// The delimiter, enclosure and line breaks as written by
/// [`LineEncoder::write_hop_line`], in the target encoding.
struct HopPieces {
    delimiter: Vec<u8>,
    quote: Vec<u8>,
    cr: Vec<u8>,
    lf: Vec<u8>,
    ending: Vec<u8>,
}

/// Values shorter than this are searched byte by byte.
const SHORT: usize = 32;

fn contains(data: &[u8], pattern: &[u8]) -> bool {
    match pattern {
        [] => false,
        // Most values are a few bytes, where a plain loop beats the set-up
        // of a vectorised search.
        [byte] if data.len() < SHORT => data.contains(byte),
        [byte] => memchr::memchr(*byte, data).is_some(),
        _ => memchr::memmem::find(data, pattern).is_some(),
    }
}

/// Whether `data` holds either pattern, searching once when both are single
/// bytes (the usual case).
fn contains_either(data: &[u8], a: &[u8], b: &[u8]) -> bool {
    match (a, b) {
        ([a], [b]) if data.len() < SHORT => data.iter().any(|c| c == a || c == b),
        ([a], [b]) => memchr::memchr2(*a, *b, data).is_some(),
        _ => contains(data, a) || contains(data, b),
    }
}

/// Serializes one record as a CSV line in the target encoding.
pub struct LineEncoder {
    writer: csv::Writer<SharedBuf>,
    buf: SharedBuf,
    encoding: TextEncoding,
    compat: bool,
    no_terminator: bool,
    delimiter: u8,
    quote: u8,
    quote_all: bool,
    ending: String,
    hop: OnceCell<HopPieces>,
    options: ConvertOptions,
}

impl LineEncoder {
    pub fn new(options: &ConvertOptions) -> LineEncoder {
        let terminator = match options.line_ending.as_deref() {
            Some("crlf") => csv::Terminator::CRLF,
            Some("cr") => csv::Terminator::Any(b'\r'),
            Some("none") => csv::Terminator::Any(0),
            Some("lf") => csv::Terminator::Any(b'\n'),
            _ if options.crlf => csv::Terminator::CRLF,
            _ => csv::Terminator::Any(b'\n'),
        };
        let writer = csv::WriterBuilder::new()
            .quote_style(if options.quote == 0 {
                csv::QuoteStyle::Never
            } else if options.quote_all {
                csv::QuoteStyle::Always
            } else {
                csv::QuoteStyle::Necessary
            })
            .quote(if options.quote == 0 {
                b'"'
            } else {
                options.quote
            })
            .delimiter(options.delimiter)
            .terminator(terminator)
            .flexible(true)
            .from_writer(SharedBuf::default());
        let buf = writer.get_ref().clone();
        LineEncoder {
            writer,
            buf,
            encoding: options.encoding,
            compat: options.cp932_compat && options.encoding == TextEncoding::ShiftJis,
            no_terminator: options.line_ending.as_deref() == Some("none"),
            delimiter: options.delimiter,
            quote: options.quote,
            quote_all: options.quote_all,
            ending: match options.line_ending.as_deref() {
                Some("crlf") => "\r\n",
                Some("cr") => "\r",
                Some("none") => "",
                Some("lf") => "\n",
                _ if options.crlf => "\r\n",
                _ => "\n",
            }
            .into(),
            hop: OnceCell::new(),
            options: options.clone(),
        }
    }

    fn encode_piece<'a>(&self, text: &'a str) -> Result<Cow<'a, [u8]>, String> {
        // UTF-8 is written as it is.
        if !self.compat && matches!(self.encoding, TextEncoding::Utf8 | TextEncoding::Utf8Bom) {
            return Ok(Cow::Borrowed(text.as_bytes()));
        }
        let text = if self.compat {
            cp932_compat(text)
        } else {
            Cow::Borrowed(text)
        };
        encode_strict(&text, self.encoding)
            .map(|mut bytes| {
                bytes.drain(..self.encoding.bom().len());
                Cow::Owned(bytes)
            })
            .map_err(|e| {
                format!(
                    "character U+{:04X} cannot be written in {}",
                    e.ch as u32, self.encoding
                )
            })
    }

    fn hop_pieces(&self) -> Result<&HopPieces, String> {
        if let Some(pieces) = self.hop.get() {
            return Ok(pieces);
        }
        let byte = |b: u8| -> Result<Vec<u8>, String> {
            if b == 0 {
                return Ok(Vec::new());
            }
            Ok(self.encode_piece(&(b as char).to_string())?.into_owned())
        };
        let pieces = HopPieces {
            delimiter: byte(self.delimiter)?,
            quote: byte(self.quote)?,
            cr: self.encode_piece("\r")?.into_owned(),
            lf: self.encode_piece("\n")?.into_owned(),
            ending: self.encode_piece(&self.ending)?.into_owned(),
        };
        Ok(self.hop.get_or_init(|| pieces))
    }

    /// Emit a Hop TextFileOutput record, using field types and encoded bytes.
    /// The entire record is prepared before writing so rejected rows leave no bytes.
    pub fn write_hop_line(
        &self,
        fields: &[String],
        is_string: &[bool],
        header: bool,
        fix_disabled: bool,
        safe_csv: bool,
        out: &mut dyn Write,
    ) -> io::Result<Result<(), String>> {
        let mut line = Vec::new();
        match self.encode_hop_line(fields, is_string, header, fix_disabled, safe_csv, &mut line) {
            Ok(()) => {
                out.write_all(&line)?;
                Ok(Ok(()))
            }
            Err(reason) => Ok(Err(reason)),
        }
    }

    /// Like [`LineEncoder::write_hop_line`], but replaces `line` with the
    /// encoded line, so that one buffer serves every row.
    pub(crate) fn encode_hop_line(
        &self,
        fields: &[String],
        is_string: &[bool],
        header: bool,
        fix_disabled: bool,
        safe_csv: bool,
        line: &mut Vec<u8>,
    ) -> Result<(), String> {
        line.clear();
        if fields.len() != is_string.len() {
            return Err("field types do not match output schema".into());
        }
        if safe_csv && self.ending.is_empty() {
            return Err("Hop output without record terminators cannot be validated as CSV".into());
        }
        if safe_csv && matches!(self.encoding, TextEncoding::Utf16Le | TextEncoding::Utf16Be) {
            return Err(
                "Hop CSV validation does not support byte-level quoting with UTF-16".into(),
            );
        }
        if safe_csv
            && !matches!(self.encoding, TextEncoding::Utf8 | TextEncoding::Utf8Bom)
            && (self.delimiter >= 0x30 || self.quote >= 0x30)
        {
            return Err("Hop output cannot safely validate these delimiter or enclosure bytes in a multibyte encoding".into());
        }
        let HopPieces {
            delimiter,
            quote,
            cr,
            lf,
            ending,
        } = self.hop_pieces()?;
        if safe_csv && delimiter.is_empty() && fields.len() > 1 {
            return Err(
                "Hop output without a separator cannot safely represent multiple columns".into(),
            );
        }
        let size = fields.iter().map(|f| f.len() + 3).sum::<usize>() + ending.len();
        line.reserve(size);
        for (index, (text, string_type)) in fields.iter().zip(is_string).enumerate() {
            if index > 0 {
                line.extend_from_slice(delimiter);
            }
            let value = self.encode_piece(text)?;
            let special = contains_either(&value, delimiter, quote);
            let quoted = !quote.is_empty()
                && if header {
                    (self.quote_all && *string_type) || (!fix_disabled && special)
                } else {
                    !value.is_empty()
                        && *string_type
                        && (self.quote_all || (!fix_disabled && special))
                };
            if safe_csv
                && ((!quoted && (special || contains(&value, cr) || contains(&value, lf)))
                    || (header && quoted && contains(&value, quote))
                    || (fields.len() == 1 && value.is_empty()))
            {
                return Err("Hop output cannot be safely read as one CSV record".into());
            }
            if quoted {
                line.extend_from_slice(quote);
            }
            if quoted && !header && contains(&value, quote) {
                let mut pos = 0;
                while pos < value.len() {
                    if value[pos..].starts_with(quote) {
                        line.extend_from_slice(quote);
                    }
                    line.push(value[pos]);
                    pos += 1;
                }
            } else {
                line.extend_from_slice(&value);
            }
            if quoted {
                line.extend_from_slice(quote);
            }
        }
        line.extend_from_slice(ending);
        Ok(())
    }

    /// What makes another encoder of the same lines.
    pub(crate) fn options(&self) -> &ConvertOptions {
        &self.options
    }

    /// Write a literal trailer without adding CSV quoting or a record terminator.
    pub fn write_raw(&self, text: &str, out: &mut dyn Write) -> io::Result<Result<(), String>> {
        let text = if self.compat {
            cp932_compat(text)
        } else {
            Cow::Borrowed(text)
        };
        match encode_strict(&text, self.encoding) {
            Ok(bytes) => {
                out.write_all(&bytes[self.encoding.bom().len()..])?;
                Ok(Ok(()))
            }
            Err(e) => Ok(Err(format!(
                "trailer character U+{:04X} cannot be written in {}",
                e.ch as u32, self.encoding
            ))),
        }
    }

    /// The encoded line (without BOM), or `Ok(Err(reason))` when a
    /// character cannot be written in the target encoding.
    pub fn encode<S: AsRef<str>>(&mut self, fields: &[S]) -> io::Result<Result<Vec<u8>, String>> {
        let mut line = Vec::new();
        Ok(self.write_line(fields, &mut line)?.map(|()| line))
    }

    /// Writes the encoded line (without BOM) to `out`, or returns
    /// `Ok(Err(reason))` without writing anything when a character cannot be
    /// written in the target encoding.
    pub fn write_line<S: AsRef<str>>(
        &mut self,
        fields: &[S],
        out: &mut dyn Write,
    ) -> io::Result<Result<(), String>> {
        if self.no_terminator && fields.iter().any(|field| field.as_ref().contains('\0')) {
            return Ok(Err("NUL cannot be written with no record terminator".into()));
        }
        if self.no_terminator && fields.iter().any(|field| field.as_ref().is_empty()) {
            return Ok(Err(
                "empty fields cannot be safely written with no record terminator".into(),
            ));
        }
        self.writer
            .write_record(fields.iter().map(|f| f.as_ref().as_bytes()))?;
        self.writer.flush()?;
        let mut buf = self.buf.0.borrow_mut();
        if self.no_terminator && buf.pop() != Some(0) {
            buf.clear();
            return Err(io::Error::other("missing CSV terminator"));
        }
        let result = if matches!(self.encoding, TextEncoding::Utf8 | TextEncoding::Utf8Bom) {
            // The fields are UTF-8 already: no conversion, no copy.
            out.write_all(&buf)?;
            Ok(())
        } else {
            let text = simdutf8::basic::from_utf8(&buf).expect("fields are UTF-8");
            let text = if self.compat {
                cp932_compat(text)
            } else {
                Cow::Borrowed(text)
            };
            match encode_strict(&text, self.encoding) {
                Ok(bytes) => {
                    out.write_all(&bytes[self.encoding.bom().len()..])?;
                    Ok(())
                }
                Err(e) => {
                    let col = fields
                        .iter()
                        .position(|f| f.as_ref().contains(e.ch))
                        .map_or(0, |i| i + 1);
                    Err(format!(
                        "field {col}: `{}` (U+{:04X}) cannot be written in {}",
                        e.ch, e.ch as u32, self.encoding
                    ))
                }
            }
        };
        // Keep the allocation for the next line.
        buf.clear();
        Ok(result)
    }
}

/// Counts from [`convert`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ConvertSummary {
    pub written: u64,
    pub rejected: u64,
}

/// Writes every good row of `reader` to `out` in the target encoding.
/// Isolated rows and rows with characters the target encoding cannot hold
/// go to `rejects` as UTF-8 CSV: `line,reason,field1,field2,...`.
pub fn convert(
    reader: &mut CsvReader,
    out: &mut dyn Write,
    rejects: Option<&mut dyn Write>,
    options: &ConvertOptions,
) -> io::Result<ConvertSummary> {
    let mut summary = ConvertSummary::default();
    let mut rejects = rejects.map(|w| csv::WriterBuilder::new().flexible(true).from_writer(w));
    if let Some(r) = rejects.as_mut() {
        r.write_record(["line", "reason", "fields..."])?;
    }
    let mut encoder = LineEncoder::new(options);
    out.write_all(options.encoding.bom())?;
    if reader.has_header() {
        let headers = reader.headers().to_vec();
        if let Err(reason) = encoder.write_line(&headers, out)? {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("header: {reason}"),
            ));
        }
    }
    // Borrowed rows: no allocation per field.
    reader.for_each_borrowed(|row| {
        let reason = match &row.bad {
            None => match encoder.write_line(row.fields, out)? {
                Ok(()) => {
                    summary.written += 1;
                    return Ok(());
                }
                Err(reason) => reason,
            },
            Some(bad) => bad.to_string(),
        };
        summary.rejected += 1;
        if let Some(r) = rejects.as_mut() {
            r.write_field(row.line.to_string())?;
            r.write_field(reason)?;
            for f in row.fields {
                r.write_field(f)?;
            }
            r.write_record(None::<&[u8]>)?;
        }
        Ok(())
    })?;
    if let Some(r) = rejects.as_mut() {
        r.flush()?;
    }
    out.flush()?;
    Ok(summary)
}

/// [`convert`] for a file read by its layout. Rows left out (title lines,
/// repeated headers, notes) are counted in the second result and written to
/// `rejects` with the reason, but are not counted as rejected.
pub fn convert_structured(
    reader: &mut StructuredReader,
    out: &mut dyn Write,
    rejects: Option<&mut dyn Write>,
    options: &ConvertOptions,
) -> io::Result<(ConvertSummary, u64)> {
    let mut summary = ConvertSummary::default();
    let mut excluded = 0;
    let mut rejects = rejects.map(|w| csv::WriterBuilder::new().flexible(true).from_writer(w));
    if let Some(r) = rejects.as_mut() {
        r.write_record(["line", "reason", "fields..."])?;
    }
    let mut encoder = LineEncoder::new(options);
    out.write_all(options.encoding.bom())?;
    if !reader.rules().header.is_empty()
        && let Err(reason) = encoder.write_line(reader.headers(), out)?
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("header: {reason}"),
        ));
    }
    while let Some(row) = reader.next_row()? {
        let (line, reason, fields) = match row {
            StructuredRow::Data { line, fields } => match encoder.write_line(&fields, out)? {
                Ok(()) => {
                    summary.written += 1;
                    continue;
                }
                Err(reason) => {
                    summary.rejected += 1;
                    (line, reason, fields)
                }
            },
            StructuredRow::Invalid {
                line,
                reason,
                fields,
            } => {
                summary.rejected += 1;
                (line, reason.to_string(), fields)
            }
            StructuredRow::Excluded { line, why, fields } => {
                excluded += 1;
                (line, why.as_str().to_string(), fields)
            }
        };
        if let Some(r) = rejects.as_mut() {
            r.write_field(line.to_string())?;
            r.write_field(reason)?;
            for f in &fields {
                r.write_field(f)?;
            }
            r.write_record(None::<&[u8]>)?;
        }
    }
    if let Some(r) = rejects.as_mut() {
        r.flush()?;
    }
    out.flush()?;
    Ok((summary, excluded))
}

#[cfg(test)]
#[path = "../tests/unit/write_tests.rs"]
mod tests;
