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
pub mod record;
pub mod sniff;
pub mod write;

use std::fmt;
use std::fs::File;
use std::io::{self, Cursor, Read};
use std::path::Path;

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
    pub quote: u8,
    /// Values treated as NULL (compared after trimming spaces).
    pub null_values: Vec<String>,
    /// Convert full-width ASCII to half-width and half-width katakana to
    /// full-width in every value (off by default).
    pub normalize_width: bool,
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
        }
    }
}

impl CsvOptions {
    pub fn is_null(&self, value: &str) -> bool {
        let v = value.trim();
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

/// Streaming CSV reader. Iterate it to get [`Row`]s; an `Err` is an I/O error
/// that ends the iteration.
pub struct CsvReader {
    detection: Detection,
    delimiter: u8,
    has_header: bool,
    headers: Vec<String>,
    renamed: Vec<(String, String)>,
    options: CsvOptions,
    inner: csv::Reader<DecodeReader<Box<dyn Read>>>,
    record: csv::StringRecord,
    done: bool,
}

impl CsvReader {
    pub fn open(path: impl AsRef<Path>, options: CsvOptions) -> io::Result<CsvReader> {
        let mut file = io::BufReader::new(File::open(path)?);
        // gzip input (`.csv.gz`), recognized by its magic bytes.
        if io::BufRead::fill_buf(&mut file)?.starts_with(&[0x1F, 0x8B]) {
            return CsvReader::from_reader(flate2::bufread::MultiGzDecoder::new(file), options);
        }
        CsvReader::from_reader(file, options)
    }

    pub fn from_reader<R: Read + 'static>(
        mut input: R,
        options: CsvOptions,
    ) -> io::Result<CsvReader> {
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
        let delimiter = options
            .delimiter
            .unwrap_or_else(|| sniff::delimiter(&text, options.quote));
        let sample_rows = sniff::parse(&text, delimiter, options.quote, 200);
        let has_header = match options.header {
            HeaderMode::Yes => true,
            HeaderMode::No => false,
            HeaderMode::Auto => sniff::has_header(&sample_rows, &options),
        };

        let stream: Box<dyn Read> = Box::new(Cursor::new(sample).chain(input));
        let decoder = DecodeReader::new(stream, encoding, ErrorMode::Replace);
        let mut inner = csv::ReaderBuilder::new()
            .delimiter(delimiter)
            .quote(options.quote)
            .has_headers(false)
            .flexible(true)
            .from_reader(decoder);
        let mut record = csv::StringRecord::new();

        let width = sample_rows.first().map_or(0, Vec::len);
        let (headers, renamed) = if has_header {
            if inner.read_record(&mut record).map_err(csv_err)? {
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

        Ok(CsvReader {
            detection,
            delimiter,
            has_header,
            headers,
            renamed,
            options,
            inner,
            record,
            done: false,
        })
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

    /// Input bytes read so far (after gzip decompression).
    pub fn bytes_read(&self) -> u64 {
        self.inner.get_ref().bytes_read()
    }
}

impl Iterator for CsvReader {
    type Item = io::Result<Row>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.done {
            return None;
        }
        match self.inner.read_record(&mut self.record) {
            Ok(false) => {
                self.done = true;
                None
            }
            Err(e) => {
                self.done = true;
                Some(Err(csv_err(e)))
            }
            Ok(true) => {
                let line = self.record.position().map_or(0, |p| p.line());
                let fields: Vec<String> = if self.options.normalize_width {
                    self.record
                        .iter()
                        .map(|f| normalize_width(f).into_owned())
                        .collect()
                } else {
                    self.record.iter().map(str::to_string).collect()
                };
                if self.headers.is_empty() {
                    // Headerless file whose sample was empty.
                    self.headers = (1..=fields.len()).map(|i| format!("column_{i}")).collect();
                }
                let expected = self.headers.len();
                let row = if let Some(i) = fields.iter().position(|f| f.contains('\u{FFFD}')) {
                    Row::Bad(BadRow {
                        line,
                        reason: BadReason::InvalidBytes {
                            encoding: self.detection.encoding,
                            column: i + 1,
                        },
                        fields,
                    })
                } else if fields.len() != expected {
                    Row::Bad(BadRow {
                        line,
                        reason: BadReason::FieldCount {
                            expected,
                            found: fields.len(),
                        },
                        fields,
                    })
                } else {
                    Row::Good(Record { line, fields })
                };
                Some(Ok(row))
            }
        }
    }
}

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
}
