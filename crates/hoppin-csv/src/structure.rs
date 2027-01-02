//! Layout of a business CSV: title lines, the header (also one over several
//! rows or moved down), repeated headers, footnotes and total rows.
//!
//! [`analyze`] only reports. Rows are left out only when a caller reads the
//! file through [`StructuredReader`] with the rules it reports, and every row
//! left out is returned with the reason.

use std::fs::File;
use std::io::{self, BufRead, Read};
use std::path::Path;

use hoppin_encoding::detect::{SAMPLE_SIZE, detect_reader};
use hoppin_encoding::{DecodeReader, Detection, DetectionReason, ErrorMode};
use serde::{Deserialize, Serialize};

use crate::infer::{ColumnType, classify};
use crate::layout::{self, FixedLines};
use crate::{BadReason, CsvOptions, CsvReader, HeaderMode, Row, delimiter_name, sniff};

/// Records looked at to find the delimiter, the width and the header.
const SAMPLE_ROWS: usize = 1000;
/// Header rows are looked for among this many records.
const HEADER_SEARCH: usize = 50;
const MAX_HEADER_ROWS: usize = 3;
const KEEP_LINES: usize = 20;
const TOTAL_WORDS: [&str; 10] = [
    "合計",
    "小計",
    "総計",
    "合计",
    "小计",
    "总计",
    "합계",
    "total",
    "subtotal",
    "grandtotal",
];

/// How to read a file, as saved by `hoppin inspect --structure-out`. The
/// header is found by its text, so the next month's file with more rows or
/// another number of title lines is read the same way.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StructureRules {
    pub delimiter: char,
    pub quote: char,
    /// The header row or rows, top first; empty for a file without one.
    pub header: Vec<Vec<String>>,
    /// Number of columns.
    pub columns: usize,
    /// Text between the parts of a column name over several header rows.
    #[serde(default = "default_join")]
    pub header_join: String,
    /// Inside quotes, this character makes a quote (or itself) literal:
    /// `\\` or NUL.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub escape: Option<char>,
    /// Spaces after a delimiter are not part of the value.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub skip_space: bool,
    /// For columns lined up with spaces: where each one starts, counting
    /// wide (CJK) characters as two. The delimiter is then not used.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub column_starts: Vec<usize>,
}

fn default_join() -> String {
    "_".into()
}

/// A count and the first line numbers.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Lines {
    pub count: u64,
    pub lines: Vec<u64>,
}

impl Lines {
    fn push(&mut self, line: u64) {
        self.count += 1;
        if self.lines.len() < KEEP_LINES {
            self.lines.push(line);
        }
    }
}

/// What [`analyze`] found.
#[derive(Debug, Clone, Serialize)]
pub struct Structure {
    pub encoding: String,
    pub delimiter: String,
    pub rules: StructureRules,
    /// Column names as they would be read.
    pub headers: Vec<String>,
    pub header_lines: Vec<u64>,
    /// Title and description lines above the table.
    pub preamble: Lines,
    pub data: u64,
    pub first_data_line: Option<u64>,
    pub last_data_line: Option<u64>,
    /// Rows that repeat the header, as between the pages of a printout.
    pub repeated_header: Lines,
    /// Notes below the table.
    pub footer: Lines,
    /// Rows that look like totals. They are data: nothing removes them.
    pub possible_totals: Lines,
    /// Rows with the wrong number of fields (rejected when read).
    pub invalid: Lines,
    /// First line of each run of 3 or more rows with another number of
    /// columns: the file may hold a second table.
    pub width_changes: Vec<u64>,
}

/// One record of the file as read.
#[derive(Debug, Clone)]
pub(crate) struct Record {
    pub(crate) line: u64,
    pub(crate) fields: Vec<String>,
    pub(crate) bad: Option<BadReason>,
}

impl From<Row> for Record {
    fn from(row: Row) -> Record {
        match row {
            Row::Good(r) => Record {
                line: r.line,
                fields: r.fields,
                bad: None,
            },
            Row::Bad(r) => Record {
                line: r.line,
                // The width is judged here, against the table's.
                bad: Some(r.reason).filter(|b| matches!(b, BadReason::InvalidBytes { .. })),
                fields: r.fields,
            },
        }
    }
}

/// Why a record is not part of the table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Excluded {
    Preamble,
    RepeatedHeader,
    Footer,
}

impl Excluded {
    pub fn as_str(self) -> &'static str {
        match self {
            Excluded::Preamble => "title line above the table",
            Excluded::RepeatedHeader => "repeated header",
            Excluded::Footer => "note below the table",
        }
    }
}

/// A record and what it is.
#[derive(Debug)]
pub enum StructuredRow {
    Data {
        line: u64,
        fields: Vec<String>,
    },
    Invalid {
        line: u64,
        reason: BadReason,
        fields: Vec<String>,
    },
    Excluded {
        line: u64,
        why: Excluded,
        fields: Vec<String>,
    },
}

/// The file, unpacked if it is gzip.
pub(crate) fn open_plain(path: &Path) -> io::Result<Box<dyn Read>> {
    let mut file = io::BufReader::new(File::open(path)?);
    Ok(if file.fill_buf()?.starts_with(&[0x1F, 0x8B]) {
        Box::new(flate2::bufread::MultiGzDecoder::new(file))
    } else {
        Box::new(file)
    })
}

fn detect(path: &Path, options: &CsvOptions) -> io::Result<(Detection, String)> {
    let mut file = open_plain(path)?;
    let (detection, sample) = match options.encoding {
        Some(encoding) => {
            let mut sample = Vec::with_capacity(SAMPLE_SIZE);
            (&mut file)
                .take(SAMPLE_SIZE as u64)
                .read_to_end(&mut sample)?;
            let d = Detection {
                encoding,
                reason: DetectionReason::Specified,
                alternatives: Vec::new(),
                errors_in_sample: 0,
            };
            (d, sample)
        }
        None => detect_reader(&mut file, options.lang)?,
    };
    let complete = sample.len() < SAMPLE_SIZE;
    let mut text = String::new();
    DecodeReader::new(&sample[..], detection.encoding, ErrorMode::Replace)
        .read_to_string(&mut text)?;
    if !complete && let Some(i) = text.rfind('\n') {
        text.truncate(i + 1);
    }
    Ok((detection, text))
}

/// The most common number of fields (at least 2) and how many rows have it.
fn modal_width(rows: &[Vec<String>]) -> (usize, usize) {
    let mut counts = std::collections::BTreeMap::<usize, usize>::new();
    for r in rows.iter().filter(|r| r.len() >= 2) {
        *counts.entry(r.len()).or_default() += 1;
    }
    counts
        .into_iter()
        .max_by_key(|&(w, n)| (n, w))
        .unwrap_or((1, rows.len()))
}

/// How the fields of a file are separated.
struct Dialect {
    delimiter: u8,
    quote: u8,
    escape: Option<u8>,
    skip_space: bool,
    column_starts: Vec<usize>,
}

/// Rows of the sample that have the most common width, in thousandths, and
/// that width.
fn shape(rows: &[Vec<String>]) -> (usize, usize) {
    let (width, n) = modal_width(rows);
    if width < 2 {
        return (0, 0);
    }
    (n * 1000 / rows.len(), width)
}

/// Delimiter and quote that give the most rows of one width; `,` wins ties.
/// `'` is the quote only when most rows have a field that starts with it, as
/// it is also an apostrophe. When none of the usual delimiters fits, spaces
/// are tried: one space as the delimiter, then columns lined up with spaces.
fn dialect(text: &str, options: &CsvOptions) -> Dialect {
    let delimiters: &[u8] = match &options.delimiter {
        Some(d) => std::slice::from_ref(d),
        None => b",\t;|",
    };
    let single = options.quote == b'"' && single_quoted(text, delimiters);
    let quote = if single { b'\'' } else { options.quote };
    let mut best = (delimiters[0], 0usize, 0usize);
    for &d in delimiters {
        let (share, width) = shape(&sniff::parse(text, d, quote, 200));
        // Share of the rows, then the width, so that a few wide rows of
        // text full of another delimiter do not win.
        let score = share * width;
        if score > best.1 {
            best = (d, score, share);
        }
    }
    let mut found = Dialect {
        delimiter: best.0,
        quote,
        escape: None,
        skip_space: false,
        column_starts: Vec::new(),
    };
    if options.delimiter.is_none()
        && best.2 < 900
        && !(best.2 >= 500 && layout::spaces_follow(text, best.0, quote))
    {
        let (share, width) = shape(&sniff::parse(text, b' ', quote, 200));
        if share >= 900 && width >= 3 && width * share > best.1 {
            found.delimiter = b' ';
            return found;
        }
        let starts = layout::column_starts(text);
        if best.2 < 600 && starts.len() >= 3 {
            found.delimiter = b' ';
            found.column_starts = starts;
            return found;
        }
    }
    found.escape = layout::escape(text, found.delimiter, quote);
    found.skip_space = layout::spaces_follow(text, found.delimiter, quote);
    found
}

/// Whether most lines have a field opened by `'`.
fn single_quoted(text: &str, delimiters: &[u8]) -> bool {
    let (mut lines, mut quoted) = (0usize, 0usize);
    for line in text.lines().filter(|l| !l.is_empty()).take(200) {
        lines += 1;
        let b = line.as_bytes();
        quoted += usize::from(
            b.iter()
                .enumerate()
                .any(|(i, &c)| c == b'\'' && (i == 0 || delimiters.contains(&b[i - 1]))),
        );
    }
    lines > 0 && quoted * 2 > lines
}

fn is_empty(v: &str, options: &CsvOptions) -> bool {
    v.trim().is_empty() || options.is_null(v)
}

fn is_text(v: &str) -> bool {
    classify(v.trim()) == ColumnType::String
}

/// Columns that mostly hold numbers, dates or booleans.
fn typed_columns(rows: &[Record], width: usize, options: &CsvOptions) -> Vec<bool> {
    (0..width)
        .map(|c| {
            let (mut typed, mut seen) = (0usize, 0usize);
            for r in rows.iter().filter(|r| r.fields.len() == width) {
                if !is_empty(&r.fields[c], options) {
                    seen += 1;
                    typed += usize::from(!is_text(&r.fields[c]));
                }
            }
            seen > 0 && typed * 2 > seen
        })
        .collect()
}

/// All text, at least half filled, and text over a column of values when
/// the table has such columns.
fn header_like(r: &Record, typed: &[bool], options: &CsvOptions) -> bool {
    if r.fields.len() != typed.len() {
        return false;
    }
    let filled = r.fields.iter().filter(|v| !is_empty(v, options)).count();
    filled * 2 >= typed.len()
        && r.fields.iter().all(|v| is_empty(v, options) || is_text(v))
        && (!typed.iter().any(|&t| t)
            || r.fields
                .iter()
                .zip(typed)
                .any(|(v, &t)| t && !is_empty(v, options)))
}

/// A group heading over the header: text with gaps.
fn group_row(r: &Record, width: usize, options: &CsvOptions) -> bool {
    let filled = r.fields.iter().filter(|v| !is_empty(v, options)).count();
    r.fields.len() == width
        && filled > 0
        && filled < width
        && r.fields
            .iter()
            .all(|v| is_empty(v, options) || is_text(v))
        // A title such as `売上実績,,,` is not a group heading.
        && (filled > 1 || r.fields.first().is_some_and(|v| is_empty(v, options)))
}

fn find_rules(sample: &[Record], dialect: Dialect, options: &CsvOptions) -> StructureRules {
    let all: Vec<Vec<String>> = sample.iter().map(|r| r.fields.clone()).collect();
    let (width, _) = modal_width(&all);
    let typed = typed_columns(sample, width, options);
    let header = (options.header != HeaderMode::No)
        .then(|| {
            sample
                .iter()
                .take(HEADER_SEARCH)
                .position(|r| header_like(r, &typed, options))
        })
        .flatten();
    let header = match header {
        Some(mut at) => {
            // A group heading with text over a column of values looks like
            // the header itself; the fuller row under it is the header.
            while sample.get(at + 1).is_some_and(|next| {
                group_row(&sample[at], width, options) && header_like(next, &typed, options)
            }) {
                at += 1;
            }
            let mut first = at;
            while first > 0
                && at - first + 1 < MAX_HEADER_ROWS
                && group_row(&sample[first - 1], width, options)
            {
                first -= 1;
            }
            sample[first..=at]
                .iter()
                .map(|r| r.fields.clone())
                .collect()
        }
        None => Vec::new(),
    };
    StructureRules {
        delimiter: char::from(dialect.delimiter),
        quote: char::from(dialect.quote),
        header,
        columns: width,
        header_join: default_join(),
        escape: dialect.escape.map(char::from),
        skip_space: dialect.skip_space,
        column_starts: dialect.column_starts,
    }
}

/// Column names: the header rows joined, a blank group heading taking the
/// text to its left.
pub fn header_names(rules: &StructureRules) -> Vec<String> {
    let width = rules.columns;
    if rules.header.is_empty() {
        return (1..=width).map(|i| format!("column_{i}")).collect();
    }
    let mut parts = vec![Vec::<&str>::new(); width];
    for (i, row) in rules.header.iter().enumerate() {
        let mut left = "";
        for (c, part) in parts.iter_mut().enumerate() {
            let mut v = row.get(c).map_or("", |v| v.trim());
            if i + 1 < rules.header.len() {
                if v.is_empty() {
                    v = left;
                }
                left = v;
            }
            if !v.is_empty() {
                part.push(v);
            }
        }
    }
    crate::unique_names(
        parts
            .into_iter()
            .map(|p| p.join(&rules.header_join))
            .collect(),
    )
}

fn same_row(a: &[String], b: &[String]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a.trim() == b.trim())
}

/// A note: at most one filled cell, and that one text.
fn note_like(r: &Record, width: usize, options: &CsvOptions) -> bool {
    if width < 2 {
        return false;
    }
    let mut filled = r.fields.iter().filter(|v| !is_empty(v, options));
    match (filled.next(), filled.next()) {
        (None, _) => true,
        (Some(v), None) => is_text(v),
        _ => false,
    }
}

pub(crate) fn is_total(fields: &[String], options: &CsvOptions) -> bool {
    fields
        .iter()
        .filter(|v| !is_empty(v, options))
        .take(2)
        .any(|v| {
            let v: String = v
                .chars()
                .filter(|c| !c.is_whitespace())
                .collect::<String>()
                .to_lowercase();
            TOTAL_WORDS.iter().any(|w| {
                v.strip_prefix(w)
                    .is_some_and(|rest| rest.is_empty() || rest.starts_with([':', '：', '(', '（']))
            })
        })
}

/// Where records come from.
enum Source {
    Delimited(CsvReader),
    Fixed(FixedLines),
}

impl Source {
    fn next_record(&mut self) -> Option<io::Result<Record>> {
        match self {
            Source::Delimited(r) => r.next().map(|row| row.map(Record::from)),
            Source::Fixed(r) => r.next_record(),
        }
    }
}

/// Reads a file as a table, following [`StructureRules`].
pub struct StructuredReader {
    reader: Source,
    options: CsvOptions,
    rules: StructureRules,
    headers: Vec<String>,
    header_lines: Vec<u64>,
    /// Records read ahead: the sample, then candidates for the footer.
    ready: std::collections::VecDeque<StructuredRow>,
    held: Vec<Record>,
    pending: std::vec::IntoIter<Record>,
    /// Index of the next sample record.
    at: usize,
    header_at: Option<(usize, usize)>,
    typed: Vec<bool>,
    /// A table row of a file without a header was seen.
    started: bool,
    encoding: String,
    done: bool,
}

impl StructuredReader {
    /// Opens `path`. With `rules`, the header they name must be in the file;
    /// without, they are found from the file.
    pub fn open(
        path: &Path,
        options: CsvOptions,
        rules: Option<StructureRules>,
    ) -> io::Result<StructuredReader> {
        let (detection, text) = detect(path, &options)?;
        let dialect = match &rules {
            Some(r) if r.delimiter.is_ascii() && r.quote.is_ascii() => Dialect {
                delimiter: r.delimiter as u8,
                quote: r.quote as u8,
                escape: match r.escape {
                    Some(c) if !c.is_ascii() => return Err(not_ascii()),
                    c => c.map(|c| c as u8),
                },
                skip_space: r.skip_space,
                column_starts: r.column_starts.clone(),
            },
            Some(_) => return Err(not_ascii()),
            None => dialect(&text, &options),
        };
        let mut reader = if dialect.column_starts.is_empty() {
            let mut read = options.clone();
            read.encoding = Some(detection.encoding);
            read.delimiter = Some(dialect.delimiter);
            read.quote = dialect.quote;
            read.header = HeaderMode::No;
            let extras = (dialect.escape, dialect.skip_space);
            Source::Delimited(CsvReader::open_exact_lines(path, read, extras)?)
        } else {
            Source::Fixed(FixedLines::open(
                path,
                detection.encoding,
                dialect.column_starts.clone(),
                dialect.quote,
                HEADER_SEARCH as u64,
            )?)
        };
        let mut sample = Vec::new();
        while sample.len() < SAMPLE_ROWS {
            match reader.next_record() {
                Some(record) => sample.push(record?),
                None => break,
            }
        }
        let rules = match rules {
            Some(r) => r,
            None => find_rules(&sample, dialect, &options),
        };
        let header_at = match rules.header.first() {
            None => None,
            Some(_) => {
                let n = rules.header.len();
                let at = sample.windows(n).position(|w| {
                    w.iter()
                        .zip(&rules.header)
                        .all(|(r, h)| same_row(&r.fields, h))
                });
                let Some(at) = at else {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        format!(
                            "the header `{}` is not in the file; its layout has changed",
                            rules
                                .header
                                .last()
                                .map_or_else(String::new, |h| h.join(","))
                        ),
                    ));
                };
                Some((at, at + n))
            }
        };
        let header_lines = header_at.map_or_else(Vec::new, |(a, b)| {
            sample[a..b].iter().map(|r| r.line).collect()
        });
        let typed = typed_columns(&sample, rules.columns, &options);
        Ok(StructuredReader {
            headers: header_names(&rules),
            header_lines,
            reader,
            options,
            rules,
            ready: Default::default(),
            held: Vec::new(),
            pending: sample.into_iter(),
            at: 0,
            header_at,
            typed,
            started: false,
            encoding: detection.encoding.to_string(),
            done: false,
        })
    }

    pub fn headers(&self) -> &[String] {
        &self.headers
    }

    pub fn rules(&self) -> &StructureRules {
        &self.rules
    }

    /// Rows held back as a possible footer turned out to be inside the table.
    fn release(&mut self) {
        for r in std::mem::take(&mut self.held) {
            let row = self.table_row(r);
            self.ready.push_back(row);
        }
    }

    fn table_row(&self, r: Record) -> StructuredRow {
        let width = self.rules.columns;
        let reason = r
            .bad
            .or((r.fields.len() != width).then_some(BadReason::FieldCount {
                expected: width,
                found: r.fields.len(),
            }));
        match reason {
            Some(reason) => StructuredRow::Invalid {
                line: r.line,
                reason,
                fields: r.fields,
            },
            None => StructuredRow::Data {
                line: r.line,
                fields: r.fields,
            },
        }
    }

    fn take(&mut self, r: Record) {
        let at = self.at;
        self.at += 1;
        if let Some((first, end)) = self.header_at {
            if at >= first && at < end {
                return;
            }
            if at < first {
                // Above a header that was moved down, values are still data.
                let data = r.fields.len() == self.rules.columns
                    && r.fields
                        .iter()
                        .zip(&self.typed)
                        .any(|(v, &t)| t && !is_empty(v, &self.options) && !is_text(v));
                let row = if data {
                    self.table_row(r)
                } else {
                    excluded(r, Excluded::Preamble)
                };
                self.ready.push_back(row);
                return;
            }
        } else if !self.started && r.fields.len() == 1 && self.rules.columns > 1 {
            // No header: title lines before the first row.
            self.ready.push_back(excluded(r, Excluded::Preamble));
            return;
        }
        self.started = true;
        if self.rules.header.iter().any(|h| same_row(h, &r.fields)) {
            self.release();
            self.ready.push_back(excluded(r, Excluded::RepeatedHeader));
        } else if note_like(&r, self.rules.columns, &self.options) {
            self.held.push(r);
            // Bounded memory: this many notes in a row are not a footer.
            if self.held.len() > SAMPLE_ROWS {
                self.release();
            }
        } else {
            self.release();
            let row = self.table_row(r);
            self.ready.push_back(row);
        }
    }

    /// The next record; `None` at the end.
    pub fn next_row(&mut self) -> io::Result<Option<StructuredRow>> {
        loop {
            if let Some(row) = self.ready.pop_front() {
                return Ok(Some(row));
            }
            if let Some(r) = self.pending.next() {
                self.take(r);
                continue;
            }
            if self.done {
                return Ok(None);
            }
            match self.reader.next_record() {
                Some(record) => self.take(record?),
                None => {
                    self.done = true;
                    for r in std::mem::take(&mut self.held) {
                        self.ready.push_back(excluded(r, Excluded::Footer));
                    }
                }
            }
        }
    }
}

fn not_ascii() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        "the delimiter, quote and escape must be ASCII characters",
    )
}

fn excluded(r: Record, why: Excluded) -> StructuredRow {
    StructuredRow::Excluded {
        line: r.line,
        why,
        fields: r.fields,
    }
}

/// Reads the whole file and reports its layout, in constant memory.
pub fn analyze(path: &Path, options: CsvOptions) -> io::Result<Structure> {
    let mut reader = StructuredReader::open(path, options.clone(), None)?;
    let mut s = Structure {
        encoding: reader.encoding.clone(),
        delimiter: delimiter_name(reader.rules.delimiter as u8),
        rules: reader.rules.clone(),
        headers: reader.headers.clone(),
        header_lines: reader.header_lines.clone(),
        preamble: Lines::default(),
        data: 0,
        first_data_line: None,
        last_data_line: None,
        repeated_header: Lines::default(),
        footer: Lines::default(),
        possible_totals: Lines::default(),
        invalid: Lines::default(),
        width_changes: Vec::new(),
    };
    // Width, length and first line of the current run of other widths.
    let mut run = (0usize, 0u64, 0u64);
    while let Some(row) = reader.next_row()? {
        match row {
            StructuredRow::Data { line, fields } => {
                run.1 = 0;
                s.data += 1;
                s.first_data_line.get_or_insert(line);
                s.last_data_line = Some(line);
                if is_total(&fields, &options) {
                    s.possible_totals.push(line);
                }
            }
            StructuredRow::Invalid { line, fields, .. } => {
                s.invalid.push(line);
                if run.1 > 0 && run.0 == fields.len() {
                    run.1 += 1;
                } else {
                    run = (fields.len(), 1, line);
                }
                if run.1 == 3 && s.width_changes.len() < KEEP_LINES {
                    s.width_changes.push(run.2);
                }
            }
            StructuredRow::Excluded { line, why, .. } => match why {
                Excluded::Preamble => s.preamble.push(line),
                Excluded::RepeatedHeader => s.repeated_header.push(line),
                Excluded::Footer => s.footer.push(line),
            },
        }
    }
    Ok(s)
}

impl Structure {
    /// Plain-text report.
    pub fn to_text(&self) -> String {
        use std::fmt::Write as _;
        let mut s = String::new();
        let mut kv = |k: &str, v: String| {
            let _ = writeln!(s, "{k:<18} {v}");
        };
        let list = |l: &Lines| {
            let mut v = l
                .lines
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(", ");
            if l.count > l.lines.len() as u64 {
                let _ = write!(v, ", ... ({} in all)", l.count);
            }
            v
        };
        kv("Encoding", self.encoding.clone());
        if self.rules.column_starts.is_empty() {
            kv("Delimiter", self.delimiter.clone());
        } else {
            kv("Delimiter", "none (columns lined up with spaces)".into());
        }
        kv("Quote", self.rules.quote.to_string());
        if let Some(e) = self.rules.escape {
            kv(
                "Escape",
                if e == '\0' {
                    "NUL".into()
                } else {
                    e.to_string()
                },
            );
        }
        kv("Columns", self.headers.join(", "));
        if self.header_lines.is_empty() {
            kv("Header", "none".into());
        } else {
            let lines: Vec<String> = self.header_lines.iter().map(ToString::to_string).collect();
            kv("Header", format!("line {}", lines.join(", ")));
        }
        if let (Some(a), Some(b)) = (self.first_data_line, self.last_data_line) {
            kv("Data", format!("{} rows, lines {a}-{b}", self.data));
        } else {
            kv("Data", "0 rows".into());
        }
        for (name, lines) in [
            ("Title lines", &self.preamble),
            ("Repeated header", &self.repeated_header),
            ("Notes below", &self.footer),
            ("Possible total", &self.possible_totals),
            ("Invalid rows", &self.invalid),
        ] {
            if lines.count > 0 {
                kv(name, format!("line {}", list(lines)));
            }
        }
        if !self.width_changes.is_empty() {
            let lines: Vec<String> = self.width_changes.iter().map(ToString::to_string).collect();
            kv("Column change", format!("line {}", lines.join(", ")));
        }
        s
    }
}

#[cfg(test)]
#[path = "../tests/unit/structure_tests.rs"]
mod tests;
