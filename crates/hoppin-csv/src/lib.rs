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
mod layout;
mod lines;
pub mod mapping;
pub mod mutate;
mod parse;
pub mod record;
pub mod sniff;
pub mod structure;
pub mod synth;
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
pub use record::{CsvLines, CsvSink, CsvSource, StructuredSource};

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
    /// Drop the fields after the last column of a longer row, instead of
    /// rejecting it.
    pub ignore_extra_fields: bool,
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
            ignore_extra_fields: false,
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
    header_line: Option<u64>,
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
    header_line: Option<u64>,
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

    /// Opens a plain file whose row lines count every line break, for
    /// [`structure`].
    pub(crate) fn open_exact_lines(
        path: &Path,
        options: CsvOptions,
        extras: (Option<u8>, bool),
    ) -> io::Result<CsvReader> {
        let file = io::BufReader::with_capacity(READ_BUF, File::open(path)?);
        let mut file = file;
        let input: Box<dyn Read> = if io::BufRead::fill_buf(&mut file)?.starts_with(&[0x1F, 0x8B]) {
            Box::new(flate2::bufread::MultiGzDecoder::new(file))
        } else {
            Box::new(file)
        };
        let mut p = prepare(input, &options, RecordWindow::default(), Ok, true)?;
        p.parser.inner.dialect_extras(extras.0, extras.1);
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

    /// Reads `input` on the calling thread.
    pub fn from_reader<R: Read + 'static>(input: R, options: CsvOptions) -> io::Result<CsvReader> {
        Self::from_reader_window(input, options, RecordWindow::default())
    }

    fn from_reader_window<R: Read + 'static>(
        input: R,
        options: CsvOptions,
        window: RecordWindow,
    ) -> io::Result<CsvReader> {
        let p = prepare(input, &options, window, Ok, false)?;
        Ok(CsvReader::assemble(
            p.detection,
            p.delimiter,
            p.has_header,
            p.headers,
            p.renamed,
            options,
            RowStream::inline(p.parser),
        )
        .with_header_line(p.header_line))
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
        if hoppin_core::limits::threads() == 1 {
            return Self::from_reader_window(input, options, window);
        }
        // Three threads: decoding, parsing, and the caller's.
        let p = prepare(input, &options, window, DecodedChunks::spawn, false)?;
        let stream = RowStream::spawn(p.parser)?;
        Ok(CsvReader::assemble(
            p.detection,
            p.delimiter,
            p.has_header,
            p.headers,
            p.renamed,
            options,
            stream,
        )
        .with_header_line(p.header_line))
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
            header_line: None,
            headers,
            renamed,
            options,
            rows,
            done: false,
        }
    }

    fn with_header_line(mut self, line: Option<u64>) -> Self {
        self.header_line = line;
        self
    }

    /// Physical 1-based line where the header record begins; no header: None.
    pub fn header_line(&self) -> Option<u64> {
        self.header_line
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
    exact_lines: bool,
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
    let mut inner = parse::Parser::new(
        rewrite(source(decoder)?),
        delimiter,
        (quote != 0).then_some(quote),
    );
    if exact_lines {
        inner.exact_lines();
    }
    let mut record = ParsedRecord::default();
    let mut ended = false;
    let mut next = |inner: &mut parse::Parser<_>, record: &mut ParsedRecord| {
        if ended || !record.read(inner)? {
            return Ok::<_, io::Error>(false);
        }
        let last = record.fields().last().map(utf8).transpose()?;
        ended = end_of_input(record.ends.len(), last, || record.line)?;
        Ok(!ended)
    };
    for _ in 0..window.skip_leading {
        if !next(&mut inner, &mut record)? {
            break;
        }
    }

    let width = sample_rows.first().map_or(0, Vec::len);
    let mut header_line = None;
    let (headers, renamed) = if has_header {
        if next(&mut inner, &mut record)? {
            header_line = Some(record.line);
            let raw = record
                .fields()
                .map(|f| utf8(f).map(str::to_string))
                .collect::<io::Result<Vec<String>>>()?;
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
        record: ParsedRecord::default(),
        expected: (!headers.is_empty()).then_some(headers.len()),
        encoding,
        normalize_width: options.normalize_width,
        ignore_extra_fields: options.ignore_extra_fields,
        skip_trailing: window.skip_trailing,
        trailing: VecDeque::new(),
    };
    Ok(Prepared {
        detection,
        delimiter,
        has_header,
        header_line,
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
const BATCH_ROWS: usize = 1024;
/// ...or fewer, once they hold this many bytes of text (wide rows).
const BATCH_BYTES: usize = 128 * 1024;
/// Batches the reader thread may be ahead of the caller. Together with the
/// batch size this bounds the memory used, whatever the file size.
const BATCHES_AHEAD: usize = 4;

/// Turns the decoded text into rows.
struct Parser<S: TextSource> {
    inner: parse::Parser<S>,
    record: ParsedRecord,
    /// Fields per row: from the header, or from the first row of a
    /// headerless file whose sample was empty.
    expected: Option<usize>,
    encoding: TextEncoding,
    normalize_width: bool,
    ignore_extra_fields: bool,
    skip_trailing: usize,
    trailing: VecDeque<ParsedRecord>,
}

/// A record on its own, where it can't go straight into a [`RawBatch`].
#[derive(Default)]
struct ParsedRecord {
    text: Vec<u8>,
    ends: Vec<usize>,
    line: u64,
}

impl ParsedRecord {
    fn read<R: Read>(&mut self, parser: &mut parse::Parser<R>) -> io::Result<bool> {
        self.text.clear();
        self.ends.clear();
        let line = parser.read(&mut self.text, &mut self.ends)?;
        self.line = line.unwrap_or(self.line);
        Ok(line.is_some())
    }

    fn fields(&self) -> impl Iterator<Item = &[u8]> {
        let mut start = 0;
        self.ends.iter().map(move |&end| {
            let field = &self.text[start..end];
            start = end;
            field
        })
    }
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
    /// One that holds nothing and has allocated nothing.
    fn empty() -> Self {
        RawBatch {
            text: Vec::new(),
            checked: String::new(),
            owned: Arc::default(),
            ends: Vec::new(),
            rows: Vec::new(),
            error: None,
            next: 0,
            rows_encoding: TextEncoding::Utf8,
        }
    }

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
        // Nothing to change or hold back: parse straight into the batch.
        let direct = !self.normalize_width && self.skip_trailing == 0;
        while !batch.is_full() {
            let first_field = batch.ends.len();
            let start = batch.text.len();
            let line = if direct {
                match self.inner.read(&mut batch.text, &mut batch.ends) {
                    Ok(None) => return false,
                    Ok(Some(line)) => {
                        let fields = batch.ends.len() - first_field;
                        let last_start = match fields {
                            1 => start,
                            _ => batch.ends[batch.ends.len() - 2],
                        };
                        let last = utf8(&batch.text[last_start..]).ok();
                        match end_of_input(fields, last, || line) {
                            Ok(false) => line,
                            end => {
                                batch.text.truncate(start);
                                batch.ends.truncate(first_field);
                                batch.error = end.err();
                                return false;
                            }
                        }
                    }
                    Err(e) => {
                        batch.text.truncate(start);
                        batch.ends.truncate(first_field);
                        batch.error = Some(e);
                        return false;
                    }
                }
            } else {
                match self.next_held() {
                    Ok(None) => return false,
                    Ok(Some(false)) => continue,
                    Ok(Some(true)) => {}
                    Err(e) => {
                        batch.error = Some(e);
                        return false;
                    }
                }
                for f in self.record.fields() {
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
                self.record.line
            };
            let mut fields = batch.ends.len() - first_field;
            let expected = *self.expected.get_or_insert(fields);
            if self.ignore_extra_fields && fields > expected {
                fields = expected;
                batch.ends.truncate(first_field + fields);
                batch
                    .text
                    .truncate(batch.ends.last().copied().unwrap_or(start));
            }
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

    /// Reads into `self.record`. `Some(false)`: the record is held back as
    /// one of the last `skip_trailing`; `None` at the end of the input.
    fn next_held(&mut self) -> io::Result<Option<bool>> {
        if !self.record.read(&mut self.inner)? {
            return Ok(None);
        }
        let last = self.record.fields().last().and_then(|f| utf8(f).ok());
        if end_of_input(self.record.ends.len(), last, || self.record.line)? {
            return Ok(None);
        }
        if self.skip_trailing > 0 {
            if self.trailing.len() < self.skip_trailing {
                self.trailing.push_back(std::mem::take(&mut self.record));
                return Ok(Some(false));
            }
            // Reuse the oldest record's buffer on the next read.
            let oldest = self.trailing.pop_front().expect("not empty");
            self.trailing
                .push_back(std::mem::replace(&mut self.record, oldest));
        }
        Ok(Some(true))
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

/// Whole rows taken from a [`CsvReader`], all of them good, to be made into
/// strings on any thread.
pub struct RawRows {
    batch: RawBatch,
    recycle: mpsc::Sender<RawBatch>,
}

impl RawRows {
    #[allow(clippy::len_without_is_empty)]
    pub fn len(&self) -> usize {
        self.batch.rows.len()
    }

    /// The records, as iterating the reader would have returned them.
    pub fn into_records(mut self) -> io::Result<Vec<Record>> {
        let mut records = Vec::with_capacity(self.len());
        while self.batch.next < self.batch.rows.len() {
            match self.batch.pop() {
                Some(Ok(Row::Good(r))) => records.push(r),
                Some(Err(e)) => return Err(e),
                _ => unreachable!("only good rows are taken"),
            }
        }
        // The parser may already be gone at the end.
        let _ = self.recycle.send(self.batch);
        Ok(records)
    }
}

impl CsvReader {
    /// The rows of the next batch, without building them, or `None` when
    /// they have to be read one by one: at the end, with a bad row or an
    /// error among them, or without a parser thread.
    pub fn take_rows(&mut self) -> Option<RawRows> {
        if self.done || self.headers.is_empty() {
            return None;
        }
        let RowStream::Threaded {
            batches,
            recycle,
            current,
            ..
        } = &mut self.rows
        else {
            return None;
        };
        if !current.has_more() {
            // The end and a failed parser thread are left to `next`.
            let batch = batches.recv().ok()?;
            let used = std::mem::replace(current, batch);
            // The thread may already be gone at the end.
            if used.rows.capacity() > 0 {
                let _ = recycle.send(used);
            }
        }
        let whole = current.next == 0
            && !current.rows.is_empty()
            && current.error.is_none()
            && current.rows.iter().all(|r| matches!(r.kind, RowKind::Good));
        if !whole {
            return None;
        }
        Some(RawRows {
            batch: std::mem::replace(current, RawBatch::empty()),
            recycle: recycle.clone(),
        })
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

pub(crate) fn unique_names(raw: Vec<String>) -> Vec<String> {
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
#[path = "../tests/unit/lib_tests.rs"]
mod tests;

/// Field-by-field CSV output comparison.
pub mod compare;
