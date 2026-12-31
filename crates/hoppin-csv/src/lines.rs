//! Line rewriting applied to decoded text before it is parsed as CSV.

use std::io::{self, BufRead, BufReader, Read};

/// The byte a multi-character separator is rewritten to.
pub(crate) const UNIT_SEPARATOR: u8 = 0x1F;

pub(crate) struct Lines<R: Read> {
    inner: BufReader<R>,
    /// Replaced by [`UNIT_SEPARATOR`] outside quoted fields.
    separator: Option<String>,
    /// What an empty line outside quotes becomes.
    blank: Option<Vec<u8>>,
    /// What a quoted empty field becomes.
    quoted_empty: Option<Vec<u8>>,
    delimiter: u8,
    quote: u8,
    quoted: bool,
    line: Vec<u8>,
    at: usize,
}

impl<R: Read> Lines<R> {
    pub(crate) fn new(
        inner: R,
        separator: Option<String>,
        blank_row_fields: Option<usize>,
        quoted_empty: Option<String>,
        delimiter: u8,
        quote: u8,
    ) -> Self {
        let delimiter = if separator.is_some() {
            UNIT_SEPARATOR
        } else {
            delimiter
        };
        // A row of empty fields; `""` keeps a one-column row from vanishing.
        let blank = blank_row_fields.map(|fields| match fields {
            0 | 1 => b"\"\"".to_vec(),
            n => vec![delimiter; n - 1],
        });
        Lines {
            inner: BufReader::new(inner),
            separator,
            blank,
            quoted_empty: quoted_empty.map(|marker| {
                let mut field = vec![quote];
                field.extend(marker.bytes());
                field.push(quote);
                field
            }),
            delimiter,
            quote,
            quoted: false,
            line: Vec::new(),
            at: 0,
        }
    }

    pub(crate) fn get_ref(&self) -> &R {
        self.inner.get_ref()
    }

    fn rewrite(&mut self) -> io::Result<()> {
        if let Some(separator) = &self.separator {
            if self.line.contains(&UNIT_SEPARATOR) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "a file with a multi-character separator cannot contain the byte 0x1F",
                ));
            }
            // The decoder yields UTF-8; a read may end inside a line but
            // `read_until` returns whole lines.
            let text = std::str::from_utf8(&self.line)
                .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
            if self.quote == 0 {
                self.line = text.replace(separator, "\u{1f}").into_bytes();
            } else {
                let starts_quoted = self.quoted;
                let (line, quoted) = split_quoted(text, separator, self.quote, starts_quoted);
                self.line = line;
                self.quoted = quoted;
                if !starts_quoted
                    && matches!(self.line.as_slice(), b"\n" | b"\r\n")
                    && let Some(blank) = &self.blank
                {
                    self.line.splice(0..0, blank.iter().copied());
                }
                self.finish_line(starts_quoted);
                return Ok(());
            }
        }
        if !self.quoted
            && matches!(self.line.as_slice(), b"\n" | b"\r\n")
            && let Some(blank) = &self.blank
        {
            self.line.splice(0..0, blank.iter().copied());
        }
        let starts_quoted = self.quoted;
        if self.quote != 0 {
            self.quoted = open_after(&self.line, self.delimiter, self.quote, self.quoted);
        }
        self.finish_line(starts_quoted);
        Ok(())
    }

    fn finish_line(&mut self, starts_quoted: bool) {
        if let Some(marked) = &self.quoted_empty
            && self.quote != 0
        {
            self.line = mark(
                &self.line,
                marked,
                self.delimiter,
                self.quote,
                starts_quoted,
            );
        }
    }
}

/// `text` with each `separator` outside quoted fields replaced by
/// [`UNIT_SEPARATOR`], and whether a quoted field is still open at its end.
/// A quote opens a field only at its start, as the CSV parser reads it; a
/// `\r` alone ends a row, too.
fn split_quoted(text: &str, separator: &str, quote: u8, mut quoted: bool) -> (Vec<u8>, bool) {
    let (bytes, separator) = (text.as_bytes(), separator.as_bytes());
    let mut out = Vec::with_capacity(bytes.len());
    let mut field_start = !quoted;
    let mut at = 0;
    while at < bytes.len() {
        if !quoted && bytes[at..].starts_with(separator) {
            out.push(UNIT_SEPARATOR);
            at += separator.len();
            field_start = true;
            continue;
        }
        let byte = bytes[at];
        if byte == quote {
            if quoted && bytes.get(at + 1) == Some(&quote) {
                out.push(byte);
                at += 1;
            } else if quoted {
                quoted = false;
            } else if field_start {
                quoted = true;
            }
        }
        field_start = !quoted && byte == b'\r';
        out.push(byte);
        at += 1;
    }
    (out, quoted)
}

/// Whether a quoted field is still open after `line`. As the CSV parser reads
/// it, a quote opens a field only at its start: in `5" pipe` it is a character.
/// A `\r` alone ends a row, so a field starts after it.
fn open_after(line: &[u8], delimiter: u8, quote: u8, mut quoted: bool) -> bool {
    let mut field_start = !quoted;
    let mut at = 0;
    while at < line.len() {
        let byte = line[at];
        if byte == quote {
            if quoted && line.get(at + 1) == Some(&quote) {
                at += 1;
            } else if quoted {
                quoted = false;
            } else if field_start {
                quoted = true;
            }
        }
        field_start = !quoted && (byte == delimiter || byte == b'\r');
        at += 1;
    }
    quoted
}

/// `line` with each field that is exactly two quotes replaced by `marked`.
fn mark(line: &[u8], marked: &[u8], delimiter: u8, quote: u8, mut quoted: bool) -> Vec<u8> {
    let mut out = Vec::with_capacity(line.len());
    let mut field_start = !quoted;
    let mut at = 0;
    while at < line.len() {
        let byte = line[at];
        let after = line.get(at + 2);
        if field_start
            && byte == quote
            && line.get(at + 1) == Some(&quote)
            && after.is_none_or(|&b| b == delimiter || b == b'\r' || b == b'\n')
        {
            out.extend_from_slice(marked);
            at += 2;
            field_start = false;
            continue;
        }
        if byte == quote {
            if quoted && line.get(at + 1) == Some(&quote) {
                out.push(byte);
                at += 1;
            } else if quoted {
                quoted = false;
            } else if field_start {
                quoted = true;
            }
        }
        field_start = !quoted && (byte == delimiter || byte == b'\r');
        out.push(byte);
        at += 1;
    }
    out
}

impl<R: Read> Read for Lines<R> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if self.separator.is_none() && self.blank.is_none() && self.quoted_empty.is_none() {
            return self.inner.read(out);
        }
        if self.at == self.line.len() {
            self.line.clear();
            self.at = 0;
            if self.inner.read_until(b'\n', &mut self.line)? == 0 {
                return Ok(0);
            }
            self.rewrite()?;
        }
        let n = out.len().min(self.line.len() - self.at);
        out[..n].copy_from_slice(&self.line[self.at..self.at + n]);
        self.at += n;
        Ok(n)
    }
}

#[cfg(test)]
#[path = "../tests/unit/lines_tests.rs"]
mod tests;

#[cfg(kani)]
#[path = "../tests/kani/lines.rs"]
mod proofs;
