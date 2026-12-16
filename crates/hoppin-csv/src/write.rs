//! Re-encoding a CSV stream (`hoppin convert`), with unmappable rows and
//! isolated rows written to a reject file instead of being dropped.

use std::cell::RefCell;
use std::io::{self, Write};
use std::rc::Rc;

use hoppin_encoding::normalize::cp932_compat;
use hoppin_encoding::{TextEncoding, encode_strict};

use crate::{CsvReader, Row};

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
}

impl Default for ConvertOptions {
    fn default() -> Self {
        ConvertOptions {
            encoding: TextEncoding::Utf8,
            delimiter: b',',
            cp932_compat: false,
            crlf: false,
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

/// Serializes one record as a CSV line in the target encoding.
pub struct LineEncoder {
    writer: csv::Writer<SharedBuf>,
    buf: SharedBuf,
    encoding: TextEncoding,
    compat: bool,
}

impl LineEncoder {
    pub fn new(options: &ConvertOptions) -> LineEncoder {
        let terminator = if options.crlf {
            csv::Terminator::CRLF
        } else {
            csv::Terminator::Any(b'\n')
        };
        let writer = csv::WriterBuilder::new()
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
        }
    }

    /// The encoded line (without BOM), or `Ok(Err(reason))` when a
    /// character cannot be written in the target encoding.
    pub fn encode<S: AsRef<str>>(&mut self, fields: &[S]) -> io::Result<Result<Vec<u8>, String>> {
        self.writer
            .write_record(fields.iter().map(|f| f.as_ref().as_bytes()))?;
        self.writer.flush()?;
        let bytes = std::mem::take(&mut *self.buf.0.borrow_mut());
        let text = String::from_utf8(bytes).expect("fields are UTF-8");
        let text = if self.compat {
            cp932_compat(&text).into_owned()
        } else {
            text
        };
        Ok(match encode_strict(&text, self.encoding) {
            Ok(mut bytes) => {
                bytes.drain(..self.encoding.bom().len());
                Ok(bytes)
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
        })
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
    let mut emit = |fields: &[String], out: &mut dyn Write| -> io::Result<Result<(), String>> {
        Ok(match encoder.encode(fields)? {
            Ok(bytes) => {
                out.write_all(&bytes)?;
                Ok(())
            }
            Err(reason) => Err(reason),
        })
    };

    if reader.has_header() {
        let headers = reader.headers().to_vec();
        if let Err(reason) = emit(&headers, out)? {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("header: {reason}"),
            ));
        }
    }
    for row in reader.by_ref() {
        let (line, reason, fields) = match row? {
            Row::Good(rec) => match emit(&rec.fields, out)? {
                Ok(()) => {
                    summary.written += 1;
                    continue;
                }
                Err(reason) => (rec.line, reason, rec.fields),
            },
            Row::Bad(bad) => (bad.line, bad.reason.to_string(), bad.fields),
        };
        summary.rejected += 1;
        if let Some(r) = rejects.as_mut() {
            let mut rec = vec![line.to_string(), reason];
            rec.extend(fields);
            r.write_record(&rec)?;
        }
    }
    if let Some(r) = rejects.as_mut() {
        r.flush()?;
    }
    out.flush()?;
    Ok(summary)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::CsvOptions;
    use std::io::Cursor;

    fn run(input: &str, options: &ConvertOptions) -> (Vec<u8>, String, ConvertSummary) {
        let mut reader = CsvReader::from_reader(
            Cursor::new(input.as_bytes().to_vec()),
            CsvOptions::default(),
        )
        .unwrap();
        let mut out = Vec::new();
        let mut rej = Vec::new();
        let summary = convert(&mut reader, &mut out, Some(&mut rej), options).unwrap();
        (out, String::from_utf8(rej).unwrap(), summary)
    }

    #[test]
    fn utf8_to_cp932_with_rejects() {
        let input = "店舗,商品\n東京,寿司\n大阪,🍣\n名古屋\n";
        let options = ConvertOptions {
            encoding: TextEncoding::ShiftJis,
            ..Default::default()
        };
        let (out, rej, summary) = run(input, &options);
        assert_eq!(
            summary,
            ConvertSummary {
                written: 1,
                rejected: 2
            }
        );
        let back = hoppin_encoding::decode_strict(&out, TextEncoding::ShiftJis).unwrap();
        assert_eq!(back, "店舗,商品\n東京,寿司\n");
        assert!(
            rej.contains("3,field 2: `🍣` (U+1F363) cannot be written in cp932,大阪,🍣"),
            "{rej}"
        );
        assert!(
            rej.contains("4,\"expected 2 fields, found 1\",名古屋"),
            "{rej}"
        );
    }

    #[test]
    fn wave_dash_compat() {
        let input = "品名\n10〜20個\n";
        let strict = ConvertOptions {
            encoding: TextEncoding::ShiftJis,
            ..Default::default()
        };
        assert_eq!(run(input, &strict).2.rejected, 1);
        let compat = ConvertOptions {
            cp932_compat: true,
            ..strict
        };
        let (out, _, summary) = run(input, &compat);
        assert_eq!(summary.rejected, 0);
        assert_eq!(
            hoppin_encoding::decode_strict(&out, TextEncoding::ShiftJis).unwrap(),
            "品名\n10～20個\n"
        );
    }

    #[test]
    fn bom_written_once_and_crlf() {
        let options = ConvertOptions {
            encoding: TextEncoding::Utf8Bom,
            crlf: true,
            ..Default::default()
        };
        let (out, _, _) = run("a,b\n1,2\n3,4\n", &options);
        assert_eq!(out, b"\xEF\xBB\xBFa,b\r\n1,2\r\n3,4\r\n");
    }
}
