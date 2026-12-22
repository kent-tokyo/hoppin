//! Line rewriting applied to decoded text before it is parsed as CSV.

use std::io::{self, BufRead, BufReader, Read};

/// The byte a multi-character separator is rewritten to.
pub(crate) const UNIT_SEPARATOR: u8 = 0x1F;

pub(crate) struct Lines<R: Read> {
    inner: BufReader<R>,
    /// Replaced by [`UNIT_SEPARATOR`]; such files have no quoting.
    separator: Option<String>,
    /// What an empty line outside quotes becomes.
    blank: Option<Vec<u8>>,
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
            self.line = text.replace(separator, "\u{1f}").into_bytes();
        }
        if let Some(blank) = &self.blank {
            if !self.quoted && matches!(self.line.as_slice(), b"\n" | b"\r\n") {
                self.line.splice(0..0, blank.iter().copied());
            }
            if self.quote != 0 && self.line.iter().filter(|&&b| b == self.quote).count() % 2 == 1 {
                self.quoted = !self.quoted;
            }
        }
        Ok(())
    }
}

impl<R: Read> Read for Lines<R> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if self.separator.is_none() && self.blank.is_none() {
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
