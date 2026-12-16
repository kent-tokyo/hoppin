//! Decoding to UTF-8, with the location of invalid bytes reported.

use std::fmt;
use std::io::{self, Read};

use encoding_rs::{Decoder, DecoderResult};

use crate::TextEncoding;

/// What to do with bytes that are not valid in the source encoding.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ErrorMode {
    /// Stop with a [`DecodeError`] (wrapped in an `io::Error` of kind
    /// `InvalidData` when reading through [`DecodeReader`]).
    #[default]
    Strict,
    /// Write U+FFFD for each invalid sequence and keep going. The errors are
    /// still counted ([`DecodeReader::error_count`]) and the first ones kept
    /// ([`DecodeReader::errors`]), so callers can isolate the affected rows.
    Replace,
}

/// Invalid input for the chosen encoding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodeError {
    pub encoding: TextEncoding,
    /// Byte offset of the first invalid byte, from the start of the input
    /// (a byte order mark counts).
    pub offset: u64,
    /// 1-based line of the invalid bytes.
    pub line: u64,
    /// The invalid bytes, when still available.
    pub bytes: Vec<u8>,
}

impl fmt::Display for DecodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "line {}: bytes not valid in {} at byte offset {}",
            self.line, self.encoding, self.offset
        )?;
        if !self.bytes.is_empty() {
            f.write_str(" (")?;
            for (i, b) in self.bytes.iter().enumerate() {
                if i > 0 {
                    f.write_str(" ")?;
                }
                write!(f, "{b:02X}")?;
            }
            f.write_str(")")?;
        }
        Ok(())
    }
}

impl std::error::Error for DecodeError {}

/// Decodes the whole input, failing on the first invalid sequence.
/// A byte order mark that matches `encoding` is removed.
pub fn decode_strict(bytes: &[u8], encoding: TextEncoding) -> Result<String, DecodeError> {
    let mut reader = DecodeReader::new(bytes, encoding, ErrorMode::Strict);
    let mut out = String::with_capacity(bytes.len());
    match reader.read_to_string(&mut out) {
        Ok(_) => Ok(out),
        Err(e) => Err(into_decode_error(e).expect("only decode errors from a slice")),
    }
}

/// Extracts the [`DecodeError`] from an `io::Error` produced by [`DecodeReader`].
pub fn into_decode_error(e: io::Error) -> Option<DecodeError> {
    e.into_inner()?.downcast::<DecodeError>().ok().map(|b| *b)
}

const IN_CAP: usize = 64 * 1024;
const OUT_CAP: usize = 128 * 1024;
const KEEP_ERRORS: usize = 100;

/// A streaming decoder: reads bytes in `encoding` from `inner` and yields
/// UTF-8. Memory use is constant regardless of input size.
pub struct DecodeReader<R> {
    inner: R,
    encoding: TextEncoding,
    mode: ErrorMode,
    decoder: Decoder,
    inbuf: Box<[u8]>,
    in_start: usize,
    in_end: usize,
    eof: bool,
    finished: bool,
    outbuf: Box<[u8]>,
    out_start: usize,
    out_end: usize,
    consumed: u64,
    newlines: u64,
    error_count: u64,
    errors: Vec<DecodeError>,
}

impl<R: Read> DecodeReader<R> {
    pub fn new(inner: R, encoding: TextEncoding, mode: ErrorMode) -> Self {
        DecodeReader {
            inner,
            encoding,
            mode,
            decoder: encoding.codec().new_decoder_with_bom_removal(),
            inbuf: vec![0; IN_CAP].into_boxed_slice(),
            in_start: 0,
            in_end: 0,
            eof: false,
            finished: false,
            outbuf: vec![0; OUT_CAP].into_boxed_slice(),
            out_start: 0,
            out_end: 0,
            consumed: 0,
            newlines: 0,
            error_count: 0,
            errors: Vec::new(),
        }
    }

    pub fn encoding(&self) -> TextEncoding {
        self.encoding
    }

    /// Number of invalid sequences seen so far (replace mode).
    pub fn error_count(&self) -> u64 {
        self.error_count
    }

    /// The first invalid sequences seen so far (at most 100).
    pub fn errors(&self) -> &[DecodeError] {
        &self.errors
    }

    /// Input bytes consumed so far.
    pub fn bytes_read(&self) -> u64 {
        self.consumed
    }

    fn fill(&mut self) -> io::Result<()> {
        self.out_start = 0;
        self.out_end = 0;
        while self.out_end == 0 && !self.finished {
            if self.in_start == self.in_end && !self.eof {
                self.in_start = 0;
                self.in_end = 0;
                let n = loop {
                    match self.inner.read(&mut self.inbuf) {
                        Ok(n) => break n,
                        Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                        Err(e) => return Err(e),
                    }
                };
                if n == 0 {
                    self.eof = true;
                }
                self.in_end = n;
            }
            // Keep room for one U+FFFD after a malformed sequence.
            let dst_end = OUT_CAP - 3;
            let (result, read, written) = self.decoder.decode_to_utf8_without_replacement(
                &self.inbuf[self.in_start..self.in_end],
                &mut self.outbuf[self.out_end..dst_end],
                self.eof,
            );
            let new = &self.outbuf[self.out_end..self.out_end + written];
            self.newlines += new.iter().filter(|&&b| b == b'\n').count() as u64;
            self.in_start += read;
            self.consumed += read as u64;
            self.out_end += written;
            match result {
                DecoderResult::InputEmpty => {
                    if self.eof {
                        self.finished = true;
                    }
                }
                DecoderResult::OutputFull => break,
                DecoderResult::Malformed(bad, extra) => {
                    let (bad, extra) = (bad as usize, extra as usize);
                    let offset = self.consumed - (bad + extra) as u64;
                    let bytes = if self.in_start >= bad + extra {
                        self.inbuf[self.in_start - bad - extra..self.in_start - extra].to_vec()
                    } else {
                        Vec::new()
                    };
                    let err = DecodeError {
                        encoding: self.encoding,
                        offset,
                        line: self.newlines + 1,
                        bytes,
                    };
                    self.error_count += 1;
                    match self.mode {
                        ErrorMode::Strict => {
                            self.finished = true;
                            return Err(io::Error::new(io::ErrorKind::InvalidData, err));
                        }
                        ErrorMode::Replace => {
                            if self.errors.len() < KEEP_ERRORS {
                                self.errors.push(err);
                            }
                            self.outbuf[self.out_end..self.out_end + 3]
                                .copy_from_slice("\u{FFFD}".as_bytes());
                            self.out_end += 3;
                        }
                    }
                }
            }
        }
        Ok(())
    }
}

impl<R: Read> Read for DecodeReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        if self.out_start == self.out_end {
            self.fill()?;
        }
        let n = buf.len().min(self.out_end - self.out_start);
        buf[..n].copy_from_slice(&self.outbuf[self.out_start..self.out_start + n]);
        self.out_start += n;
        Ok(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strict_reports_offset_and_line() {
        // "あ\nい" in CP932 followed by a lone lead byte 0x82 and ASCII.
        let mut bytes = b"\x82\xA0\n\x82\xA2".to_vec();
        bytes.extend_from_slice(b"\n\x82");
        let err = decode_strict(&bytes, TextEncoding::ShiftJis).unwrap_err();
        assert_eq!(err.line, 3);
        assert_eq!(err.offset, 6);
        assert!(err.to_string().contains("line 3"), "{err}");
    }

    #[test]
    fn invalid_utf8_mid_file() {
        let bytes = b"a,b\n1,\xFF\xFE\n".to_vec();
        let err = decode_strict(&bytes, TextEncoding::Utf8).unwrap_err();
        assert_eq!(err.offset, 6);
        assert_eq!(err.line, 2);
        assert_eq!(err.bytes, vec![0xFF]);
    }

    #[test]
    fn replace_mode_counts_errors() {
        let bytes = b"ok\n\xFF\nok\n\xFE\n".to_vec();
        let mut r = DecodeReader::new(&bytes[..], TextEncoding::Utf8, ErrorMode::Replace);
        let mut s = String::new();
        r.read_to_string(&mut s).unwrap();
        assert_eq!(s, "ok\n\u{FFFD}\nok\n\u{FFFD}\n");
        assert_eq!(r.error_count(), 2);
        assert_eq!(r.errors()[0].line, 2);
        assert_eq!(r.errors()[1].line, 4);
    }

    #[test]
    fn bom_is_removed() {
        let s = decode_strict(b"\xEF\xBB\xBF\xE5\xA3\xB2", TextEncoding::Utf8Bom).unwrap();
        assert_eq!(s, "売");
        let s = decode_strict(b"\xEF\xBB\xBF\xE5\xA3\xB2", TextEncoding::Utf8).unwrap();
        assert_eq!(s, "売");
        let s = decode_strict(b"\xFF\xFE\xF2\x58", TextEncoding::Utf16Le).unwrap();
        assert_eq!(s, "売");
    }

    #[test]
    fn streaming_across_buffer_boundaries() {
        // A multi-byte character split across reads must decode correctly.
        let text = "売上明細表,金額\n".repeat(20_000);
        let (bytes, _, _) = encoding_rs::SHIFT_JIS.encode(&text);
        struct Trickle<'a>(&'a [u8]);
        impl Read for Trickle<'_> {
            fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
                let n = buf.len().min(7).min(self.0.len());
                buf[..n].copy_from_slice(&self.0[..n]);
                self.0 = &self.0[n..];
                Ok(n)
            }
        }
        let mut r = DecodeReader::new(Trickle(&bytes), TextEncoding::ShiftJis, ErrorMode::Strict);
        let mut out = String::new();
        r.read_to_string(&mut out).unwrap();
        assert_eq!(out, text);
        assert_eq!(r.bytes_read(), bytes.len() as u64);
    }

    #[test]
    fn truncated_tail_is_an_error() {
        let err = decode_strict(b"abc\x82", TextEncoding::ShiftJis).unwrap_err();
        assert_eq!(err.offset, 3);
    }
}
