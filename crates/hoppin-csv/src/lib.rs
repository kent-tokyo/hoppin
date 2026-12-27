//! Streaming CSV / TSV reader for business files in any CJK encoding.
//!
//! - the encoding is detected (or given) and decoded on the fly, so memory
//!   use does not grow with the file size
//! - the delimiter (`,` `\t` `;` `|`) and whether the first row is a header
//!   are detected from the first 64 KiB
//! - rows with the wrong number of fields or undecodable bytes are returned
//!   as [`BadRow`]s with their line number instead of stopping the run
//! - column types are inferred with [`infer::ColumnInference`]

pub mod infer;
pub mod inspect;
mod lines;
pub mod record;
pub mod sniff;
mod verified;
pub mod write;

use std::collections::VecDeque;
use std::fmt;
use std::fs::File;
use std::io::{self, Cursor, Read};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, mpsc};

use hoppin_core::locale::ValueFormat;
use hoppin_encoding::detect::{SAMPLE_SIZE, detect_reader};
use hoppin_encoding::normalize::normalize_width;
use hoppin_encoding::{
    DecodeReader, Detection, DetectionReason, ErrorMode, LangHint, TextEncoding,
};

pub use infer::{ColumnInference, ColumnType};
pub use inspect::{Inspection, inspect, inspect_with_types};
pub use record::{CsvSink, CsvSource};

/// Whether the first row holds column names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HeaderMode {
    /// Decide from the data: the first row is a header unless it looks like
    /// data (a number or date in a column of numbers or dates).
    #[default]
    Auto,
    Yes,
    No,
}

/// Options for [`CsvReader`].
#[derive(Debug, Clone)]
pub struct CsvOptions {
    /// `None`: detect.
    pub encoding: Option<TextEncoding>,
    /// Expected language, to tell legacy encodings apart.
    pub lang: Option<LangHint>,
    /// `None`: detect.
    pub delimiter: Option<u8>,
    pub header: HeaderMode,
    /// ASCII quote byte; zero disables quoted fields.
    pub quote: u8,
    /// Values treated as NULL (compared after trimming spaces).
    pub null_values: Vec<String>,
    /// Convert full-width ASCII to half-width and half-width katakana to
    /// full-width in every value (off by default).
    pub normalize_width: bool,
    /// How numbers and dates are written (`--decimal`, `--date-order`,
    /// `--locale`), for type inference and loads.
    pub format: ValueFormat,
    /// A literal separator of several characters. Such files are split on it
    /// as written, without quoting.
    pub separator_text: Option<String>,
    /// Keep empty lines as rows of this many empty fields.
    pub blank_row_fields: Option<usize>,
    /// Read a quoted empty field (`""`) as this text, to keep it apart from
    /// an empty unquoted one.
    pub quoted_empty: Option<String>,
}

impl Default for CsvOptions {
    fn default() -> Self {
        CsvOptions {
            encoding: None,
            lang: None,
            delimiter: None,
            header: HeaderMode::Auto,
            quote: b'"',
            null_values: vec![String::new(), "NULL".into(), "null".into(), "\\N".into()],
            normalize_width: false,
            format: ValueFormat::default(),
            separator_text: None,
            blank_row_fields: None,
            quoted_empty: None,
        }
    }
}

impl CsvOptions {
    pub fn is_null(&self, value: &str) -> bool {
        // Keep in step with `ColumnInference::add_at`.
        // Most values have nothing to trim: they start and end with a
        // printable ASCII byte.
        let printable = |b: Option<&u8>| b.is_some_and(|b| b.is_ascii_graphic());
        let v = if printable(value.as_bytes().first()) && printable(value.as_bytes().last()) {
            value
        } else {
            value.trim()
        };
        self.null_values.iter().any(|n| n == v)
    }
}

/// A row with the expected number of fields.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Record {
    /// 1-based line in the file where the row starts.
    pub line: u64,
    pub fields: Vec<String>,
}

/// Why a row was isolated.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BadReason {
    FieldCount {
        expected: usize,
        found: usize,
    },
    /// The row contains bytes that are not valid in the file's encoding;
    /// `column` is the 1-based field that contains them.
    InvalidBytes {
        encoding: TextEncoding,
        column: usize,
    },
}

impl fmt::Display for BadReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BadReason::FieldCount { expected, found } => {
                write!(f, "expected {expected} fields, found {found}")
            }
            BadReason::InvalidBytes { encoding, column } => {
                write!(
                    f,
                    "column {column}: bytes not valid in {encoding} (shown as U+FFFD)"
                )
            }
        }
    }
}

/// A row that could not be read as a normal record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BadRow {
    pub line: u64,
    pub reason: BadReason,
    pub fields: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Row {
    Good(Record),
    Bad(BadRow),
}

/// Records to discard at the start and end of a CSV input.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RecordWindow {
    /// Discarded before the header or first data record.
    pub skip_leading: usize,
    /// Discarded after the last data record.
    pub skip_trailing: usize,
}

/// Streaming CSV reader. Iterate it to get [`Row`]s; an `Err` is an I/O error
/// that ends the iteration.
///
/// Readers made with [`CsvReader::open`] or [`CsvReader::from_reader_threaded`]
/// decode and parse on a background thread, a few hundred rows ahead of the
/// caller, so that reading overlaps with whatever the caller does with the
/// rows. The rows, their order and every error are the same either way.
pub struct CsvReader {
    detection: Detection,
    delimiter: u8,
    has_header: bool,
    headers: Vec<String>,
    renamed: Vec<(String, String)>,
    options: CsvOptions,
    rows: RowStream,
    done: bool,
}

/// The input of [`CsvReader::from_reader`] after the sample was taken.
type Input<R> = io::Chain<Cursor<Vec<u8>>, R>;

/// Everything [`CsvReader`] needs, before the rows are read.
struct Prepared<S: TextSource> {
    detection: Detection,
    delimiter: u8,
    has_header: bool,
    headers: Vec<String>,
    renamed: Vec<(String, String)>,
    parser: Parser<lines::Lines<WithEnd<S>>>,
}

impl CsvReader {
    /// Opens a file (plain or gzip) and reads it on a background thread.
    pub fn open(path: impl AsRef<Path>, options: CsvOptions) -> io::Result<CsvReader> {
        Self::open_window(path, options, RecordWindow::default())
    }

    pub(crate) fn open_window(
        path: impl AsRef<Path>,
        options: CsvOptions,
        window: RecordWindow,
    ) -> io::Result<CsvReader> {
        let mut file = io::BufReader::with_capacity(READ_BUF, File::open(path)?);
        // gzip input (`.csv.gz`), recognized by its magic bytes.
        if io::BufRead::fill_buf(&mut file)?.starts_with(&[0x1F, 0x8B]) {
            return CsvReader::from_reader_threaded_window(
                flate2::bufread::MultiGzDecoder::new(file),
                options,
                window,
            );
        }
        CsvReader::from_reader_threaded_window(file, options, window)
    }

    /// Verify the exact source bytes as they are read. A mismatch is an I/O
    /// error, including when it is detected after rows have been emitted.
    pub(crate) fn open_verified_window(
        path: impl AsRef<Path>,
        options: CsvOptions,
        window: RecordWindow,
        digest: [u8; 32],
        bytes: Option<u64>,
    ) -> io::Result<CsvReader> {
        let source = verified::VerifiedReader::new(File::open(path)?, digest, bytes);
        let mut file = io::BufReader::with_capacity(READ_BUF, source);
        if io::BufRead::fill_buf(&mut file)?.starts_with(&[0x1F, 0x8B]) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "verified CSV input does not support gzip",
            ));
        }
        CsvReader::from_reader_threaded_window(file, options, window)
    }

    /// Reads `input` on the calling thread.
    pub fn from_reader<R: Read + 'static>(input: R, options: CsvOptions) -> io::Result<CsvReader> {
        let p = prepare(input, &options, RecordWindow::default(), Ok)?;
        Ok(CsvReader::assemble(
            p.detection,
            p.delimiter,
            p.has_header,
            p.headers,
            p.renamed,
            options,
            RowStream::inline(p.parser),
        ))
    }

    /// Like [`CsvReader::from_reader`], but decodes and parses on a
    /// background thread. Detection, the layout sniffing and the header row
    /// are still read before this returns.
    pub fn from_reader_threaded<R: Read + Send + 'static>(
        input: R,
        options: CsvOptions,
    ) -> io::Result<CsvReader> {
        Self::from_reader_threaded_window(input, options, RecordWindow::default())
    }

    fn from_reader_threaded_window<R: Read + Send + 'static>(
        input: R,
        options: CsvOptions,
        window: RecordWindow,
    ) -> io::Result<CsvReader> {
        // Three threads: decoding, parsing, and the caller's.
        let p = prepare(input, &options, window, DecodedChunks::spawn)?;
        let stream = RowStream::spawn(p.parser)?;
        Ok(CsvReader::assemble(
            p.detection,
            p.delimiter,
            p.has_header,
            p.headers,
            p.renamed,
            options,
            stream,
        ))
    }

    fn assemble(
        detection: Detection,
        delimiter: u8,
        has_header: bool,
        headers: Vec<String>,
        renamed: Vec<(String, String)>,
        options: CsvOptions,
        rows: RowStream,
    ) -> CsvReader {
        CsvReader {
            detection,
            delimiter,
            has_header,
            headers,
            renamed,
            options,
            rows,
            done: false,
        }
    }

    pub fn detection(&self) -> &Detection {
        &self.detection
    }

    pub fn encoding(&self) -> TextEncoding {
        self.detection.encoding
    }

    pub fn delimiter(&self) -> u8 {
        self.delimiter
    }

    pub fn has_header(&self) -> bool {
        self.has_header
    }

    /// Column names: from the header row (empty names become `column_N`,
    /// duplicates get `_2`, `_3`, ...) or `column_1`, `column_2`, ...
    pub fn headers(&self) -> &[String] {
        &self.headers
    }

    /// Header names that were empty or duplicated and got a new name:
    /// `(as in the file, as used)`.
    pub fn renamed_headers(&self) -> &[(String, String)] {
        &self.renamed
    }

    pub fn options(&self) -> &CsvOptions {
        &self.options
    }

    /// Input bytes read so far (after gzip decompression). Once the rows are
    /// all read, this is the size of the input.
    pub fn bytes_read(&self) -> u64 {
        self.rows.bytes_read()
    }
}

/// Detects the encoding and layout and reads the header row. The decoded
/// text comes from `source(decoder)`: the decoder itself, or a thread that
/// runs it.
fn prepare<R: Read, S: TextSource>(
    mut input: R,
    options: &CsvOptions,
    window: RecordWindow,
    source: impl FnOnce(DecodeReader<Input<R>>) -> io::Result<S>,
) -> io::Result<Prepared<S>> {
    let (detection, sample) = match options.encoding {
        Some(e) => {
            let mut sample = Vec::with_capacity(SAMPLE_SIZE);
            (&mut input)
                .take(SAMPLE_SIZE as u64)
                .read_to_end(&mut sample)?;
            let d = Detection {
                encoding: e,
                reason: DetectionReason::Specified,
                alternatives: Vec::new(),
                errors_in_sample: 0,
            };
            (d, sample)
        }
        None => detect_reader(&mut input, options.lang)?,
    };
    let complete = sample.len() < SAMPLE_SIZE;
    let encoding = detection.encoding;

    // Decode the sample (lossy) to sniff the layout.
    let mut text = String::new();
    DecodeReader::new(&sample[..], encoding, ErrorMode::Replace).read_to_string(&mut text)?;
    if !complete {
        // Drop the last, possibly cut, line.
        if let Some(i) = text.rfind('\n') {
            text.truncate(i + 1);
        }
    }
    let quote = options.quote;
    let mut window = window;
    // The line Excel reads the delimiter from is not data.
    let excel = (options.separator_text.is_none() && window.skip_leading == 0)
        .then(|| excel_delimiter(&text))
        .flatten()
        .filter(|d| options.delimiter.is_none_or(|o| o == *d));
    if excel.is_some() {
        window.skip_leading = 1;
    }
    let delimiter = match (&options.separator_text, options.delimiter) {
        (Some(_), _) => lines::UNIT_SEPARATOR,
        (None, Some(delimiter)) => delimiter,
        (None, None) if let Some(delimiter) = excel => delimiter,
        (None, None) => sniff::delimiter_after(&text, quote, window.skip_leading),
    };
    let rewrite = |input: S| {
        lines::Lines::new(
            WithEnd::new(input),
            options.separator_text.clone(),
            options.blank_row_fields,
            options.quoted_empty.clone(),
            delimiter,
            quote,
        )
    };
    if options.separator_text.is_some()
        || options.blank_row_fields.is_some()
        || options.quoted_empty.is_some()
    {
        let mut rewritten = String::new();
        lines::Lines::new(
            text.as_bytes(),
            options.separator_text.clone(),
            options.blank_row_fields,
            options.quoted_empty.clone(),
            delimiter,
            quote,
        )
        .read_to_string(&mut rewritten)?;
        text = rewritten;
    }
    let limit = 200usize.saturating_add(window.skip_leading);
    let sample_rows = sniff::parse(&text, delimiter, quote, limit);
    let sample_end = if complete && sample_rows.len() < limit {
        sample_rows.len().saturating_sub(window.skip_trailing)
    } else {
        sample_rows.len()
    };
    let sample_rows = &sample_rows[window.skip_leading.min(sample_end)..sample_end];
    let has_header = match options.header {
        HeaderMode::Yes => true,
        HeaderMode::No => false,
        HeaderMode::Auto => sniff::has_header(sample_rows, options),
    };
    let stream = Cursor::new(sample).chain(input);
    let decoder = DecodeReader::new(stream, encoding, ErrorMode::Replace);
    let mut inner = csv::ReaderBuilder::new()
        .delimiter(delimiter)
        .quote(quote)
        .quoting(quote != 0)
        .has_headers(false)
        .flexible(true)
        .buffer_capacity(READ_BUF)
        .from_reader(rewrite(source(decoder)?));
    let mut record = csv::StringRecord::new();
    let mut ended = false;
    let mut next = |inner: &mut csv::Reader<_>, record: &mut csv::StringRecord| {
        if ended || !inner.read_record(record).map_err(csv_err)? {
            return Ok::<_, io::Error>(false);
        }
        ended = end_of_input(
            record.len(),
            record.get(record.len().wrapping_sub(1)),
            || record.position().map_or(0, |p| p.line()),
        )?;
        Ok(!ended)
    };
    for _ in 0..window.skip_leading {
        if !next(&mut inner, &mut record)? {
            break;
        }
    }

    let width = sample_rows.first().map_or(0, Vec::len);
    let (headers, renamed) = if has_header {
        if next(&mut inner, &mut record)? {
            let raw: Vec<String> = record.iter().map(str::to_string).collect();
            let names = unique_names(raw.clone());
            let renamed = raw
                .into_iter()
                .zip(&names)
                .filter(|(r, n)| r.trim() != n.as_str())
                .map(|(r, n)| (r, n.clone()))
                .collect();
            (names, renamed)
        } else {
            (Vec::new(), Vec::new())
        }
    } else {
        (
            (1..=width).map(|i| format!("column_{i}")).collect(),
            Vec::new(),
        )
    };
    let parser = Parser {
        inner,
        record: csv::ByteRecord::new(),
        expected: (!headers.is_empty()).then_some(headers.len()),
        encoding,
        normalize_width: options.normalize_width,
        skip_trailing: window.skip_trailing,
        trailing: VecDeque::new(),
    };
    Ok(Prepared {
        detection,
        delimiter,
        has_header,
        headers,
        renamed,
        parser,
    })
}

/// `;` of a first line `sep=;`, which Excel writes and reads.
fn excel_delimiter(text: &str) -> Option<u8> {
    let line = text.trim_start_matches('\u{feff}').lines().next()?;
    match line.strip_prefix("sep=")?.as_bytes() {
        [d @ (b',' | b';' | b'\t' | b'|')] => Some(*d),
        _ => None,
    }
}

/// Size of the read and parse buffers.
const READ_BUF: usize = 64 * 1024;
/// Rows handed from the reader thread to the caller at a time...
const BATCH_ROWS: usize = 256;
/// ...or fewer, once they hold this many bytes of text (wide rows).
const BATCH_BYTES: usize = 128 * 1024;
/// Batches the reader thread may be ahead of the caller. Together with the
/// batch size this bounds the memory used, whatever the file size.
const BATCHES_AHEAD: usize = 4;

/// Turns the decoded text into rows.
struct Parser<S: TextSource> {
    inner: csv::Reader<S>,
    record: csv::ByteRecord,
    /// Fields per row: from the header, or from the first row of a
    /// headerless file whose sample was empty.
    expected: Option<usize>,
    encoding: TextEncoding,
    normalize_width: bool,
    skip_trailing: usize,
    trailing: VecDeque<csv::ByteRecord>,
}

/// What kind of row a [`RawRow`] is.
#[derive(Clone, Copy)]
enum RowKind {
    Good,
    InvalidBytes { column: usize },
    FieldCount { expected: usize },
}

#[derive(Clone, Copy)]
struct RawRow {
    line: u64,
    kind: RowKind,
    /// Its fields are `ends[first_field..first_field + fields]`.
    first_field: usize,
    fields: usize,
}

/// Rows in one flat buffer: the text of every field, back to back, and
/// where each field ends. Only the caller's thread allocates the
/// `String`s of a [`Row`] (allocating on one thread and freeing on another
/// is slow with some allocators), and the buffers are reused.
struct RawBatch {
    /// UTF-8 (the decoder's output), checked by whoever reads it as text.
    text: Vec<u8>,
    /// `text`, moved here and checked, when rows are taken one by one.
    checked: String,
    /// Set once rows are taken one by one, so that the parser checks the
    /// batches that follow on its own thread.
    owned: Arc<AtomicBool>,
    ends: Vec<usize>,
    rows: Vec<RawRow>,
    /// The error that ended the input, after the rows.
    error: Option<io::Error>,
    /// Next row to hand out.
    next: usize,
    /// The input's encoding, for [`BadReason::InvalidBytes`].
    rows_encoding: TextEncoding,
}

impl Default for RawBatch {
    fn default() -> Self {
        RawBatch {
            text: Vec::with_capacity(BATCH_BYTES + 4096),
            checked: String::new(),
            owned: Arc::default(),
            ends: Vec::new(),
            rows: Vec::with_capacity(BATCH_ROWS),
            error: None,
            next: 0,
            rows_encoding: TextEncoding::Utf8,
        }
    }
}

impl RawBatch {
    /// Checks the whole batch once, rather than each field of it.
    fn check(&mut self) -> io::Result<()> {
        if !self.text.is_empty() {
            self.checked =
                String::from_utf8(std::mem::take(&mut self.text)).map_err(|_| not_utf8())?;
        }
        Ok(())
    }

    fn clear(&mut self) {
        if !self.checked.is_empty() {
            self.text = std::mem::take(&mut self.checked).into_bytes();
        }
        self.text.clear();
        self.ends.clear();
        self.rows.clear();
        self.error = None;
        self.next = 0;
    }

    fn is_full(&self) -> bool {
        self.rows.len() >= BATCH_ROWS || self.text.len() >= BATCH_BYTES
    }

    fn has_more(&self) -> bool {
        self.next < self.rows.len() || self.error.is_some()
    }

    /// The next row, then the error if there is one; `None` when used up.
    fn pop(&mut self) -> Option<io::Result<Row>> {
        let Some(raw) = self.rows.get(self.next).copied() else {
            return self.error.take().map(Err);
        };
        self.next += 1;
        self.owned.store(true, Ordering::Relaxed);
        if let Err(e) = self.check() {
            return Some(Err(e));
        }
        let mut fields = Vec::with_capacity(raw.fields);
        let mut start = if raw.first_field == 0 {
            0
        } else {
            self.ends[raw.first_field - 1]
        };
        for &end in &self.ends[raw.first_field..raw.first_field + raw.fields] {
            fields.push(self.checked[start..end].to_string());
            start = end;
        }
        let line = raw.line;
        Some(Ok(match raw.kind {
            RowKind::Good => Row::Good(Record { line, fields }),
            RowKind::InvalidBytes { column } => Row::Bad(BadRow {
                line,
                reason: BadReason::InvalidBytes {
                    encoding: self.rows_encoding,
                    column,
                },
                fields,
            }),
            RowKind::FieldCount { expected } => Row::Bad(BadRow {
                line,
                reason: BadReason::FieldCount {
                    expected,
                    found: raw.fields,
                },
                fields,
            }),
        }))
    }
}

impl<S: TextSource> Parser<S> {
    /// Appends rows to `batch` until it is full. Returns `false` at the end
    /// of the input (or after an error, which is stored in the batch).
    fn fill(&mut self, batch: &mut RawBatch) -> bool {
        batch.rows_encoding = self.encoding;
        let more = self.fill_rows(batch);
        mark_invalid(batch);
        more
    }

    fn fill_rows(&mut self, batch: &mut RawBatch) -> bool {
        while !batch.is_full() {
            // Bytes, not `StringRecord`: the decoder's output is UTF-8
            // already, and the reader checks it once per batch (SIMD).
            match self.inner.read_byte_record(&mut self.record) {
                Ok(false) => return false,
                Err(e) => {
                    batch.error = Some(csv_err(e));
                    return false;
                }
                Ok(true) => {}
            }
            let fields = self.record.len();
            let last = self.record.get(fields.wrapping_sub(1));
            match end_of_input(fields, last.and_then(|f| utf8(f).ok()), || {
                self.record.position().map_or(0, |p| p.line())
            }) {
                Ok(false) => {}
                Ok(true) => return false,
                Err(e) => {
                    batch.error = Some(e);
                    return false;
                }
            }
            if self.skip_trailing > 0 {
                if self.trailing.len() < self.skip_trailing {
                    self.trailing.push_back(std::mem::take(&mut self.record));
                    continue;
                }
                // Reuse the oldest record's buffer on the next read.
                let oldest = self.trailing.pop_front().unwrap();
                self.trailing
                    .push_back(std::mem::replace(&mut self.record, oldest));
            }
            let line = self.record.position().map_or(0, |p| p.line());
            let first_field = batch.ends.len();
            for f in self.record.iter() {
                if self.normalize_width {
                    match utf8(f) {
                        Ok(f) => batch.text.extend_from_slice(normalize_width(f).as_bytes()),
                        Err(e) => {
                            batch.error = Some(e);
                            return false;
                        }
                    }
                } else {
                    batch.text.extend_from_slice(f);
                }
                batch.ends.push(batch.text.len());
            }
            let fields = batch.ends.len() - first_field;
            let expected = *self.expected.get_or_insert(fields);
            let kind = if fields != expected {
                RowKind::FieldCount { expected }
            } else {
                RowKind::Good
            };
            batch.rows.push(RawRow {
                line,
                kind,
                first_field,
                fields,
            });
        }
        true
    }

    fn bytes_read(&self) -> u64 {
        self.inner.get_ref().bytes_read()
    }
}

/// A line after the input's last one. It is read as a record of its own
/// unless a quoted field was left open, which takes it in.
const END: &str = "\u{4}hoppin-end\u{4}";

/// Whether a record with `fields` fields ending in `last` is the [`END`]
/// line; an error when the line is the end of a longer value.
fn end_of_input(fields: usize, last: Option<&str>, line: impl FnOnce() -> u64) -> io::Result<bool> {
    match last {
        Some(last) if last.ends_with(END) => {
            if fields == 1 && last == END {
                Ok(true)
            } else {
                Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!(
                        "line {}: a quoted value is opened and never closed, so the rest of the \
                         file would be read as one value; close the quote",
                        line()
                    ),
                ))
            }
        }
        _ => Ok(false),
    }
}

/// `inner` followed by the [`END`] line.
struct WithEnd<S> {
    inner: S,
    /// The last byte of `inner`, to start [`END`] on a new line.
    last: Option<u8>,
    tail: Option<(Vec<u8>, usize)>,
}

impl<S> WithEnd<S> {
    fn new(inner: S) -> WithEnd<S> {
        WithEnd {
            inner,
            last: None,
            tail: None,
        }
    }
}

impl<S: Read> Read for WithEnd<S> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        if self.tail.is_none() {
            let n = self.inner.read(buf)?;
            if n > 0 {
                self.last = Some(buf[n - 1]);
                return Ok(n);
            }
            let mut tail = Vec::new();
            if !matches!(self.last, None | Some(b'\n' | b'\r')) {
                tail.push(b'\n');
            }
            tail.extend_from_slice(END.as_bytes());
            self.tail = Some((tail, 0));
        }
        let (tail, at) = self.tail.as_mut().expect("set above");
        let n = buf.len().min(tail.len() - *at);
        buf[..n].copy_from_slice(&tail[*at..*at + n]);
        *at += n;
        Ok(n)
    }
}

impl<S: TextSource> TextSource for WithEnd<S> {
    fn bytes_read(&self) -> u64 {
        self.inner.bytes_read()
    }
}

/// Decoded (UTF-8) text and how much input it came from.
trait TextSource: Read {
    fn bytes_read(&self) -> u64;
}

impl<S: TextSource> TextSource for lines::Lines<S> {
    fn bytes_read(&self) -> u64 {
        self.get_ref().bytes_read()
    }
}

impl<R: Read> TextSource for DecodeReader<R> {
    fn bytes_read(&self) -> u64 {
        DecodeReader::bytes_read(self)
    }
}

/// Decoded text in chunks of this size...
const CHUNK: usize = 64 * 1024;
/// ...at most this many ahead of the parser.
const CHUNKS_AHEAD: usize = 4;

/// A [`DecodeReader`] running on its own thread, read in chunks.
struct DecodedChunks {
    chunks: mpsc::Receiver<io::Result<Vec<u8>>>,
    recycle: mpsc::Sender<Vec<u8>>,
    current: Vec<u8>,
    pos: usize,
    bytes_read: Arc<AtomicU64>,
    thread: Option<std::thread::JoinHandle<()>>,
    done: bool,
}

impl DecodedChunks {
    fn spawn<R: Read + Send + 'static>(mut decoder: DecodeReader<R>) -> io::Result<DecodedChunks> {
        let (tx, rx) = mpsc::sync_channel(CHUNKS_AHEAD);
        let (recycle, reuse) = mpsc::channel::<Vec<u8>>();
        let bytes_read = Arc::new(AtomicU64::new(decoder.bytes_read()));
        let progress = Arc::clone(&bytes_read);
        let thread = std::thread::Builder::new()
            .name("hoppin-decode".into())
            .spawn(move || {
                loop {
                    let mut chunk = reuse.try_recv().unwrap_or_default();
                    chunk.resize(CHUNK, 0);
                    let mut filled = 0;
                    let result = loop {
                        match decoder.read(&mut chunk[filled..]) {
                            Ok(0) => break Ok(()),
                            Ok(n) => {
                                filled += n;
                                if filled == CHUNK {
                                    break Ok(());
                                }
                            }
                            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                            Err(e) => break Err(e),
                        }
                    };
                    chunk.truncate(filled);
                    // Published before the chunk is sent, so the reader sees
                    // the final count at the end of the text.
                    progress.store(decoder.bytes_read(), Ordering::Release);
                    let end = filled == 0;
                    let sent = match result {
                        Ok(()) if end => true,
                        Ok(()) => tx.send(Ok(chunk)).is_ok(),
                        Err(e) => {
                            // The text before the error first.
                            if filled > 0 && tx.send(Ok(chunk)).is_err() {
                                break;
                            }
                            let _ = tx.send(Err(e));
                            false
                        }
                    };
                    // A send error means the reader was dropped: stop.
                    if end || !sent {
                        break;
                    }
                }
            })?;
        Ok(DecodedChunks {
            chunks: rx,
            recycle,
            current: Vec::new(),
            pos: 0,
            bytes_read,
            thread: Some(thread),
            done: false,
        })
    }
}

impl Read for DecodedChunks {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        while self.pos == self.current.len() {
            if self.done {
                return Ok(0);
            }
            match self.chunks.recv() {
                Ok(Ok(chunk)) => {
                    let used = std::mem::replace(&mut self.current, chunk);
                    self.pos = 0;
                    let _ = self.recycle.send(used);
                }
                Ok(Err(e)) => {
                    self.done = true;
                    return Err(e);
                }
                // The thread is done. A panic must not look like the end of
                // the text.
                Err(_) => {
                    self.done = true;
                    if self.thread.take().is_some_and(|t| t.join().is_err()) {
                        return Err(io::Error::other("the decoding thread failed"));
                    }
                }
            }
        }
        let n = buf.len().min(self.current.len() - self.pos);
        buf[..n].copy_from_slice(&self.current[self.pos..self.pos + n]);
        self.pos += n;
        Ok(n)
    }
}

impl TextSource for DecodedChunks {
    fn bytes_read(&self) -> u64 {
        self.bytes_read.load(Ordering::Acquire)
    }
}

enum RowStream {
    Inline {
        parser: Box<dyn FillBatch>,
        batch: RawBatch,
        more: bool,
    },
    Threaded {
        batches: mpsc::Receiver<RawBatch>,
        recycle: mpsc::Sender<RawBatch>,
        current: RawBatch,
        bytes_read: Arc<AtomicU64>,
        thread: Option<std::thread::JoinHandle<()>>,
    },
}

/// [`Parser`] without its input type.
trait FillBatch {
    fn fill(&mut self, batch: &mut RawBatch) -> bool;
    fn bytes_read(&self) -> u64;
}

impl<S: TextSource> FillBatch for Parser<S> {
    fn fill(&mut self, batch: &mut RawBatch) -> bool {
        Parser::fill(self, batch)
    }

    fn bytes_read(&self) -> u64 {
        Parser::bytes_read(self)
    }
}

impl RowStream {
    fn inline<S: TextSource + 'static>(parser: Parser<S>) -> RowStream {
        RowStream::Inline {
            parser: Box::new(parser),
            batch: RawBatch::default(),
            more: true,
        }
    }

    fn spawn<S: TextSource + Send + 'static>(mut parser: Parser<S>) -> io::Result<RowStream> {
        let (tx, rx) = mpsc::sync_channel::<RawBatch>(BATCHES_AHEAD);
        let (recycle, reuse) = mpsc::channel::<RawBatch>();
        let bytes_read = Arc::new(AtomicU64::new(parser.bytes_read()));
        let progress = Arc::clone(&bytes_read);
        let owned = Arc::new(AtomicBool::new(false));
        let taken = Arc::clone(&owned);
        let thread = std::thread::Builder::new()
            .name("hoppin-csv-reader".into())
            .spawn(move || {
                loop {
                    let mut batch = reuse.try_recv().unwrap_or_default();
                    batch.clear();
                    batch.owned = Arc::clone(&taken);
                    let more = parser.fill(&mut batch);
                    if taken.load(Ordering::Relaxed)
                        && let Err(e) = batch.check()
                    {
                        batch.rows.clear();
                        batch.error = Some(e);
                    }
                    // Published before the batch is sent, so the caller sees
                    // the final count once it has the last batch.
                    progress.store(parser.bytes_read(), Ordering::Release);
                    // A send error means the reader was dropped: stop.
                    if tx.send(batch).is_err() || !more {
                        break;
                    }
                }
            })?;
        Ok(RowStream::Threaded {
            batches: rx,
            recycle,
            current: RawBatch::default(),
            bytes_read,
            thread: Some(thread),
        })
    }

    /// Makes sure the current batch has a row or an error left. `Ok(false)`
    /// at the end of the input.
    fn ensure(&mut self) -> io::Result<bool> {
        match self {
            RowStream::Inline {
                parser,
                batch,
                more,
            } => loop {
                if batch.has_more() {
                    return Ok(true);
                }
                if !*more {
                    return Ok(false);
                }
                batch.clear();
                *more = parser.fill(batch);
            },
            RowStream::Threaded {
                batches,
                recycle,
                current,
                thread,
                ..
            } => loop {
                if current.has_more() {
                    return Ok(true);
                }
                match batches.recv() {
                    Ok(batch) => {
                        let used = std::mem::replace(current, batch);
                        // The thread may already be gone at the end.
                        let _ = recycle.send(used);
                    }
                    // The thread is done. A panic must not look like the end
                    // of the file.
                    Err(_) => {
                        if thread.take().is_some_and(|t| t.join().is_err()) {
                            return Err(io::Error::other("the CSV reader thread failed"));
                        }
                        return Ok(false);
                    }
                }
            },
        }
    }

    fn current(&mut self) -> &mut RawBatch {
        match self {
            RowStream::Inline { batch, .. } => batch,
            RowStream::Threaded { current, .. } => current,
        }
    }

    fn next_row(&mut self) -> Option<io::Result<Row>> {
        match self.ensure() {
            Ok(true) => self.current().pop(),
            Ok(false) => None,
            Err(e) => Some(Err(e)),
        }
    }

    fn bytes_read(&self) -> u64 {
        match self {
            RowStream::Inline { parser, .. } => parser.bytes_read(),
            RowStream::Threaded { bytes_read, .. } => bytes_read.load(Ordering::Acquire),
        }
    }
}

/// A row borrowed from the reader's buffer; see
/// [`CsvReader::for_each_borrowed`].
#[derive(Debug)]
pub struct BorrowedRow<'a> {
    /// 1-based line in the file where the row starts.
    pub line: u64,
    /// `None` for a good row.
    pub bad: Option<BadReason>,
    pub fields: &'a [&'a str],
}

impl BorrowedRow<'_> {
    /// The row as [`CsvReader`]'s iterator returns it.
    pub fn to_row(&self) -> Row {
        let fields = self.fields.iter().map(|f| f.to_string()).collect();
        match &self.bad {
            None => Row::Good(Record {
                line: self.line,
                fields,
            }),
            Some(reason) => Row::Bad(BadRow {
                line: self.line,
                reason: reason.clone(),
                fields,
            }),
        }
    }
}

impl CsvReader {
    /// Calls `f` with every remaining row, without allocating the fields:
    /// the same rows, in the same order, as iterating the reader. An error
    /// from `f` or from the input ends the reading and is returned.
    pub fn for_each_borrowed(
        &mut self,
        mut f: impl FnMut(&BorrowedRow<'_>) -> io::Result<()>,
    ) -> io::Result<()> {
        let CsvReader {
            rows,
            headers,
            done,
            ..
        } = self;
        while !*done {
            match rows.ensure() {
                Ok(true) => {}
                Ok(false) => {
                    *done = true;
                    break;
                }
                Err(e) => {
                    *done = true;
                    return Err(e);
                }
            }
            let RawBatch {
                text,
                checked,
                ends,
                rows: raw_rows,
                error,
                next,
                rows_encoding,
                owned: _,
            } = rows.current();
            let text = if checked.is_empty() {
                match utf8(text) {
                    Ok(t) => t,
                    Err(e) => {
                        *done = true;
                        return Err(e);
                    }
                }
            } else {
                checked.as_str()
            };
            let mut fields: Vec<&str> = Vec::new();
            while let Some(raw) = raw_rows.get(*next).copied() {
                *next += 1;
                fields.clear();
                let mut start = if raw.first_field == 0 {
                    0
                } else {
                    ends[raw.first_field - 1]
                };
                for &end in &ends[raw.first_field..raw.first_field + raw.fields] {
                    fields.push(&text[start..end]);
                    start = end;
                }
                if headers.is_empty() {
                    // Headerless file whose sample was empty.
                    *headers = (1..=fields.len()).map(|i| format!("column_{i}")).collect();
                }
                let bad = match raw.kind {
                    RowKind::Good => None,
                    RowKind::InvalidBytes { column } => Some(BadReason::InvalidBytes {
                        encoding: *rows_encoding,
                        column,
                    }),
                    RowKind::FieldCount { expected } => Some(BadReason::FieldCount {
                        expected,
                        found: raw.fields,
                    }),
                };
                let row = BorrowedRow {
                    line: raw.line,
                    bad,
                    fields: &fields,
                };
                if let Err(e) = f(&row) {
                    *done = true;
                    return Err(e);
                }
            }
            if let Some(e) = error.take() {
                *done = true;
                return Err(e);
            }
        }
        Ok(())
    }
}

impl Iterator for CsvReader {
    type Item = io::Result<Row>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.done {
            return None;
        }
        match self.rows.next_row() {
            None => {
                self.done = true;
                None
            }
            Some(Err(e)) => {
                self.done = true;
                Some(Err(e))
            }
            Some(Ok(row)) => {
                if self.headers.is_empty() {
                    // Headerless file whose sample was empty.
                    let n = match &row {
                        Row::Good(r) => r.fields.len(),
                        Row::Bad(b) => b.fields.len(),
                    };
                    self.headers = (1..=n).map(|i| format!("column_{i}")).collect();
                }
                Some(Ok(row))
            }
        }
    }
}

/// `bytes` as text. The decoder only writes UTF-8 and CSV fields are split
/// at ASCII bytes, so this fails only on a bug.
fn utf8(bytes: &[u8]) -> io::Result<&str> {
    simdutf8::basic::from_utf8(bytes).map_err(|_| not_utf8())
}

fn not_utf8() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "decoded text is not UTF-8")
}

/// Marks each row holding U+FFFD with the first such field. The batch is
/// searched once, and field by field only when it has one.
fn mark_invalid(batch: &mut RawBatch) {
    let text = &batch.text;
    if memchr::memmem::find(text, REPLACEMENT).is_none() {
        return;
    }
    let finder = memchr::memmem::Finder::new(REPLACEMENT);
    let mut start = 0;
    for row in &mut batch.rows {
        let ends = &batch.ends[row.first_field..row.first_field + row.fields];
        let mut column = None;
        for (i, &end) in ends.iter().enumerate() {
            if column.is_none() && finder.find(&text[start..end]).is_some() {
                column = Some(i + 1);
            }
            start = end;
        }
        if let Some(column) = column {
            row.kind = RowKind::InvalidBytes { column };
        }
    }
}

/// U+FFFD in UTF-8.
const REPLACEMENT: &[u8] = "\u{FFFD}".as_bytes();

fn csv_err(e: csv::Error) -> io::Error {
    match e.into_kind() {
        csv::ErrorKind::Io(e) => e,
        other => io::Error::new(io::ErrorKind::InvalidData, format!("{other:?}")),
    }
}

fn unique_names(raw: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::with_capacity(raw.len());
    for (i, name) in raw.into_iter().enumerate() {
        let base = if name.trim().is_empty() {
            format!("column_{}", i + 1)
        } else {
            name.trim().to_string()
        };
        let mut candidate = base.clone();
        let mut n = 2;
        while out.contains(&candidate) {
            candidate = format!("{base}_{n}");
            n += 1;
        }
        out.push(candidate);
    }
    out
}

/// Human-readable delimiter name.
pub fn delimiter_name(d: u8) -> String {
    match d {
        b',' => "comma (,)".into(),
        b'\t' => "tab".into(),
        b';' => "semicolon (;)".into(),
        b'|' => "pipe (|)".into(),
        other => format!("`{}`", other as char),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(bytes: &[u8], options: CsvOptions) -> (CsvReader, Vec<Row>) {
        let mut r = CsvReader::from_reader(Cursor::new(bytes.to_vec()), options).unwrap();
        let rows: Vec<Row> = r.by_ref().map(Result::unwrap).collect();
        (r, rows)
    }

    #[test]
    fn sjis_with_backslash_trail_bytes() {
        // ソ and 表 end in 0x5C in CP932.
        let text = "商品,数量\nソース表示,2\n";
        let bytes = hoppin_encoding::encode_strict(text, TextEncoding::ShiftJis).unwrap();
        let (r, rows) = read(&bytes, CsvOptions::default());
        assert_eq!(r.encoding(), TextEncoding::ShiftJis);
        assert_eq!(r.headers(), ["商品", "数量"]);
        assert_eq!(
            rows,
            vec![Row::Good(Record {
                line: 2,
                fields: vec!["ソース表示".into(), "2".into()]
            })]
        );
    }

    #[test]
    fn bad_rows_are_isolated() {
        let mut bytes = b"a,b\n1,2\n3\n".to_vec();
        bytes.extend_from_slice(b"4,\xFF\n5,6\n");
        let (_, rows) = read(
            &bytes,
            CsvOptions {
                encoding: Some(TextEncoding::Utf8),
                ..Default::default()
            },
        );
        assert!(matches!(rows[0], Row::Good(_)));
        assert!(matches!(
            &rows[1],
            Row::Bad(BadRow {
                line: 3,
                reason: BadReason::FieldCount {
                    expected: 2,
                    found: 1
                },
                ..
            })
        ));
        assert!(matches!(
            &rows[2],
            Row::Bad(BadRow {
                line: 4,
                reason: BadReason::InvalidBytes { .. },
                ..
            })
        ));
        assert!(matches!(&rows[3], Row::Good(Record { line: 5, .. })));
    }

    #[test]
    fn headerless_detection() {
        let (r, rows) = read(b"2026-11-01,100\n2026-11-02,200\n", CsvOptions::default());
        assert!(!r.has_header());
        assert_eq!(r.headers(), ["column_1", "column_2"]);
        assert_eq!(rows.len(), 2);
    }

    #[test]
    fn duplicate_and_empty_header_names() {
        let (r, _) = read(
            b"amount,,amount\nx,y,z\n",
            CsvOptions {
                header: HeaderMode::Yes,
                ..Default::default()
            },
        );
        assert_eq!(r.headers(), ["amount", "column_2", "amount_2"]);
        assert_eq!(
            r.renamed_headers(),
            [
                (String::new(), "column_2".to_string()),
                ("amount".to_string(), "amount_2".to_string())
            ]
        );
    }

    #[test]
    fn tsv_and_width_normalization() {
        let text = "コード\t名前\nＡ００１\tｶﾞｲﾄﾞ\n";
        let options = CsvOptions {
            normalize_width: true,
            ..Default::default()
        };
        let (r, rows) = read(text.as_bytes(), options);
        assert_eq!(r.delimiter(), b'\t');
        assert_eq!(
            rows,
            vec![Row::Good(Record {
                line: 2,
                fields: vec!["A001".into(), "ガイド".into()]
            })]
        );
    }

    #[test]
    fn large_streaming_input() {
        let mut text = String::from("店舗,金額\n");
        for i in 0..50_000 {
            text.push_str(&format!("東京店{i},{i}\n"));
        }
        let bytes = hoppin_encoding::encode_strict(&text, TextEncoding::ShiftJis).unwrap();
        let (r, rows) = read(&bytes, CsvOptions::default());
        assert_eq!(rows.len(), 50_000);
        assert!(rows.iter().all(|r| matches!(r, Row::Good(_))));
        assert_eq!(r.bytes_read(), bytes.len() as u64);
        let Row::Good(last) = rows.last().unwrap() else {
            unreachable!()
        };
        assert_eq!(last.fields, ["東京店49999", "49999"]);
    }

    /// Rows with every kind of problem, long enough for many batches.
    fn mixed_input() -> Vec<u8> {
        let mut bytes = "店舗,金額,備考\n".as_bytes().to_vec();
        for i in 0..5_000 {
            match i % 7 {
                0 => bytes.extend_from_slice(format!("東京店{i},{i}\n").as_bytes()),
                1 => bytes.extend_from_slice(b"\xFF\xFE,1,x\n"),
                2 => bytes.extend_from_slice("\"改行\nあり\",\"1,234\",ｶﾞｲﾄﾞ\n".as_bytes()),
                3 => bytes.extend_from_slice("a,b,c,d\n".as_bytes()),
                4 => bytes.extend_from_slice("\u{FFFD},2,\n".as_bytes()),
                _ => {
                    bytes.extend_from_slice(format!("大阪店,{},\"\"\"q\"\"\"\n", i * 3).as_bytes())
                }
            }
        }
        bytes
    }

    #[test]
    fn threaded_and_inline_read_the_same_rows() {
        for normalize_width in [false, true] {
            let options = CsvOptions {
                encoding: Some(TextEncoding::Utf8),
                normalize_width,
                ..Default::default()
            };
            let bytes = mixed_input();
            let (inline, rows) = read(&bytes, options.clone());
            let mut threaded =
                CsvReader::from_reader_threaded(Cursor::new(bytes.clone()), options).unwrap();
            let threaded_rows: Vec<Row> = threaded.by_ref().map(Result::unwrap).collect();
            assert_eq!(rows, threaded_rows);
            assert_eq!(inline.headers(), threaded.headers());
            assert_eq!(threaded.bytes_read(), bytes.len() as u64);
            assert!(rows.iter().any(|r| matches!(r, Row::Bad(_))));
        }
    }

    #[test]
    fn borrowed_rows_match_the_iterator() {
        let bytes = mixed_input();
        let options = CsvOptions::default();
        let (_, rows) = read(&bytes, options.clone());
        // Start with the iterator, then switch to borrowed rows mid-batch.
        let mut r = CsvReader::from_reader_threaded(Cursor::new(bytes), options).unwrap();
        let mut got: Vec<Row> = r.by_ref().take(10).map(Result::unwrap).collect();
        r.for_each_borrowed(|row| {
            got.push(row.to_row());
            Ok(())
        })
        .unwrap();
        assert_eq!(rows, got);
        assert!(r.next().is_none());
    }

    #[test]
    fn threaded_headerless_names_and_short_rows() {
        let options = CsvOptions {
            header: HeaderMode::No,
            ..Default::default()
        };
        let mut r = CsvReader::from_reader_threaded(Cursor::new(b"1,2,3\n4,5\n".to_vec()), options)
            .unwrap();
        let rows: Vec<Row> = r.by_ref().map(Result::unwrap).collect();
        assert_eq!(r.headers(), ["column_1", "column_2", "column_3"]);
        assert!(matches!(rows[1], Row::Bad(_)));
    }

    #[test]
    fn dropping_a_threaded_reader_early_stops_it() {
        let bytes = mixed_input().repeat(20);
        let mut r =
            CsvReader::from_reader_threaded(Cursor::new(bytes), CsvOptions::default()).unwrap();
        assert!(r.next().is_some());
        drop(r);
    }
}

/// Field-by-field CSV output comparison.
pub mod compare;
