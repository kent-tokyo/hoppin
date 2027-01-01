//! Splitting decoded text into records.
//!
//! Reads text exactly as the `csv` crate does with its defaults and
//! `flexible(true)` (`tests` below compare the two): a row ends at `\n`,
//! `\r` or `\r\n`, empty lines are skipped, a quote opens a value only at
//! its start and `""` inside it is a quote. Unlike the crate it appends a
//! record's fields straight to the caller's buffer.

use std::io::{self, Read};

/// Size of the read buffer.
const BUF: usize = 64 * 1024;

pub(crate) struct Parser<R> {
    inner: R,
    buf: Box<[u8]>,
    /// The unread bytes are `buf[at..len]`.
    at: usize,
    len: usize,
    /// Bytes that end an unquoted value.
    ends_value: [bool; 256],
    delimiter: u8,
    /// `None` when quotes have no meaning.
    quote: Option<u8>,
    /// Line of the next byte, counted by `\n`.
    line: u64,
    /// The last record ended with `\r`: a `\n` right after belongs to it.
    after_cr: bool,
    started: bool,
    /// Report the line a record starts on, counting the line breaks before
    /// it. Off, lines are those of the `csv` crate, which reports a record
    /// after CRLF or empty lines on an earlier line.
    exact_lines: bool,
    /// Inside quotes, this byte makes a following quote or itself literal.
    escape: Option<u8>,
    /// Spaces before a value are not part of it.
    skip_space: bool,
}

/// Where the parser stands inside a record.
#[derive(Clone, Copy)]
enum State {
    ValueStart,
    Unquoted,
    Quoted,
    /// After the escape byte inside a quoted value.
    Escape,
    /// After a quote inside a quoted value.
    Quote,
}

impl<R: Read> Parser<R> {
    pub(crate) fn new(inner: R, delimiter: u8, quote: Option<u8>) -> Self {
        let mut ends_value = [false; 256];
        for b in [delimiter, b'\r', b'\n'] {
            ends_value[usize::from(b)] = true;
        }
        Parser {
            inner,
            buf: vec![0; BUF].into_boxed_slice(),
            at: 0,
            len: 0,
            ends_value,
            delimiter,
            quote,
            line: 1,
            after_cr: false,
            started: false,
            exact_lines: false,
            escape: None,
            skip_space: false,
        }
    }

    pub(crate) fn exact_lines(&mut self) {
        self.exact_lines = true;
    }

    pub(crate) fn dialect_extras(&mut self, escape: Option<u8>, skip_space: bool) {
        self.escape = escape;
        self.skip_space = skip_space;
    }

    pub(crate) fn get_ref(&self) -> &R {
        &self.inner
    }

    /// Whether there is another byte, reading more if the buffer is used up.
    fn more(&mut self) -> io::Result<bool> {
        if self.at < self.len {
            return Ok(true);
        }
        self.at = 0;
        self.len = 0;
        loop {
            match self.inner.read(&mut self.buf) {
                Ok(n) => {
                    self.len = n;
                    return Ok(n > 0);
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) => return Err(e),
            }
        }
    }

    /// Drops a byte order mark at the start of the input.
    fn skip_bom(&mut self) -> io::Result<()> {
        self.started = true;
        while self.len < 3 {
            match self.inner.read(&mut self.buf[self.len..])? {
                0 => break,
                n => self.len += n,
            }
        }
        if self.buf[..self.len].starts_with(b"\xEF\xBB\xBF") {
            self.at = 3;
        }
        Ok(())
    }

    /// Appends the next record's values to `text`, and where each ends to
    /// `ends`. Returns the record's line, or `None` at the end of the input.
    pub(crate) fn read(
        &mut self,
        text: &mut Vec<u8>,
        ends: &mut Vec<usize>,
    ) -> io::Result<Option<u64>> {
        if !self.started {
            self.skip_bom()?;
        }
        let line = self.line;
        if self.after_cr {
            self.after_cr = false;
            if self.more()? && self.buf[self.at] == b'\n' {
                self.at += 1;
                self.line += 1;
            }
        }
        // Empty lines.
        loop {
            if !self.more()? {
                return Ok(None);
            }
            match self.buf[self.at] {
                b'\n' => self.line += 1,
                b'\r' => {}
                _ => break,
            }
            self.at += 1;
        }
        let line = if self.exact_lines { self.line } else { line };
        let mut state = State::ValueStart;
        loop {
            if !self.more()? {
                // The input ends the record.
                ends.push(text.len());
                return Ok(Some(line));
            }
            let chunk = &self.buf[self.at..self.len];
            match state {
                State::ValueStart if self.skip_space && chunk[0] == b' ' => self.at += 1,
                State::ValueStart if self.quote == Some(chunk[0]) => {
                    self.at += 1;
                    state = State::Quoted;
                }
                State::ValueStart | State::Unquoted => {
                    let n = chunk.iter().position(|&b| self.ends_value[usize::from(b)]);
                    let Some(n) = n else {
                        text.extend_from_slice(chunk);
                        self.at = self.len;
                        state = State::Unquoted;
                        continue;
                    };
                    text.extend_from_slice(&chunk[..n]);
                    let end = chunk[n];
                    self.at += n + 1;
                    ends.push(text.len());
                    if end != self.delimiter {
                        self.end_record(end);
                        return Ok(Some(line));
                    }
                    state = State::ValueStart;
                }
                State::Quoted => {
                    let quote = self.quote.unwrap_or_default();
                    let n = match self.escape {
                        Some(escape) => memchr::memchr2(quote, escape, chunk),
                        None => memchr::memchr(quote, chunk),
                    };
                    let value = &chunk[..n.unwrap_or(chunk.len())];
                    self.line += memchr::memchr_iter(b'\n', value).count() as u64;
                    text.extend_from_slice(value);
                    self.at += value.len();
                    if let Some(n) = n {
                        self.at += 1;
                        state = if chunk[n] == quote {
                            State::Quote
                        } else {
                            State::Escape
                        };
                    }
                }
                State::Escape => {
                    // Only a quote or the escape byte is taken literally, so
                    // that `C:\dir` keeps its backslash.
                    let byte = chunk[0];
                    if self.quote == Some(byte) || self.escape == Some(byte) {
                        text.push(byte);
                        self.at += 1;
                    } else {
                        text.extend(self.escape);
                    }
                    state = State::Quoted;
                }
                State::Quote => {
                    let byte = chunk[0];
                    self.at += 1;
                    if self.quote == Some(byte) {
                        text.push(byte);
                        state = State::Quoted;
                    } else if byte == self.delimiter {
                        ends.push(text.len());
                        state = State::ValueStart;
                    } else if byte == b'\r' || byte == b'\n' {
                        ends.push(text.len());
                        self.end_record(byte);
                        return Ok(Some(line));
                    } else {
                        // Text after the closing quote belongs to the value.
                        text.push(byte);
                        state = State::Unquoted;
                    }
                }
            }
        }
    }

    fn end_record(&mut self, byte: u8) {
        if byte == b'\n' {
            self.line += 1;
        } else {
            self.after_cr = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Gives at most `step` bytes a read.
    struct Trickle<'a>(&'a [u8], usize);

    impl Read for Trickle<'_> {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            let n = buf.len().min(self.1).min(self.0.len());
            buf[..n].copy_from_slice(&self.0[..n]);
            self.0 = &self.0[n..];
            Ok(n)
        }
    }

    type Records = Vec<(u64, Vec<Vec<u8>>)>;

    fn ours(input: &[u8], delimiter: u8, quote: Option<u8>, step: usize) -> Records {
        let mut parser = Parser::new(Trickle(input, step), delimiter, quote);
        let mut all = Vec::new();
        let (mut text, mut ends) = (Vec::new(), Vec::new());
        loop {
            text.clear();
            ends.clear();
            let Some(line) = parser.read(&mut text, &mut ends).unwrap() else {
                return all;
            };
            let mut start = 0;
            let fields = ends
                .iter()
                .map(|&end| {
                    let field = text[start..end].to_vec();
                    start = end;
                    field
                })
                .collect();
            all.push((line, fields));
        }
    }

    fn theirs(input: &[u8], delimiter: u8, quote: Option<u8>, step: usize) -> Records {
        let mut reader = csv::ReaderBuilder::new()
            .delimiter(delimiter)
            .quote(quote.unwrap_or(0))
            .quoting(quote.is_some())
            .has_headers(false)
            .flexible(true)
            .from_reader(Trickle(input, step));
        let mut record = csv::ByteRecord::new();
        let mut all = Vec::new();
        while reader.read_byte_record(&mut record).unwrap() {
            let line = record.position().unwrap().line();
            all.push((line, record.iter().map(<[u8]>::to_vec).collect()));
        }
        all
    }

    fn compare(input: &[u8], delimiter: u8, quote: Option<u8>, step: usize) {
        assert_eq!(
            ours(input, delimiter, quote, step),
            theirs(input, delimiter, quote, step),
            "{:?} delimiter {delimiter} quote {quote:?} step {step}",
            String::from_utf8_lossy(input)
        );
    }

    #[test]
    fn reads_like_the_csv_crate() {
        const PIECES: [&[u8]; 12] = [
            b",",
            b"\t",
            b"\"",
            b"'",
            b"\r",
            b"\n",
            b"\r\n",
            b"a",
            b"bc",
            b" ",
            "あ".as_bytes(),
            b"\xEF\xBB\xBF",
        ];
        // xorshift: the same inputs every run.
        let mut seed = 0x2545_F491_4F6C_DD1Du64;
        let mut next = move |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % n as u64) as usize
        };
        for round in 0..40_000 {
            let input: Vec<u8> = (0..next(24))
                .flat_map(|_| PIECES[next(PIECES.len())].iter().copied())
                .collect();
            let delimiter = if round % 3 == 0 { b'\t' } else { b',' };
            let quote = [Some(b'"'), Some(b'\''), None][round % 4 % 3];
            // The crate drops a byte order mark only when its first read
            // holds all of it.
            let step = if input.starts_with(b"\xEF") || next(2) == 0 {
                BUF
            } else {
                1 + next(4)
            };
            compare(&input, delimiter, quote, step);
        }
    }

    #[test]
    fn values_longer_than_the_buffer() {
        let long = "x\n\"\"y,".repeat(BUF / 3);
        let input = format!("a,\"{long}\",{}\r\nb,c\r\n", "z".repeat(BUF + 7));
        for step in [BUF, 4093] {
            compare(input.as_bytes(), b',', Some(b'"'), step);
        }
    }
}
