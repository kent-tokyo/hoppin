//! Excel input for Hoppin.
//!
//! Reads `.xlsx` / `.xlsm` (Strict OOXML too), `.xlsb`, `.xls` (Excel 97–2003
//! and Excel 5.0/95), `.ods`, and the files that business systems save with
//! an `.xls` extension although they are something else: HTML tables,
//! SpreadsheetML 2003 XML and CSV / TSV. See `docs/excel-compat.md` for the
//! files Apache POI (and so Apache Hop) can't read.
//!
//! - The real format is found from the content ([`sniff`]), not the extension.
//! - `.xlsx` and `.xlsb` sheets are streamed cell by cell, so memory stays flat
//!   on sheets with millions of cells.
//! - Dates are recognised from the cell's number format, including Japanese
//!   era formats that Calamine and POI miss ([`numfmt`]); the 1904 date
//!   system is honoured; furigana (phonetic runs) never ends up in values.
//! - The header row is found automatically (title rows above the table are
//!   skipped) or given; CJK column names are kept as they are.

pub mod cell;
pub mod html;
pub mod inspect;
pub mod numfmt;
pub mod range;
pub mod sniff;
mod source;
pub mod ssml;

mod layout;
mod layout_fast;
mod produce;
mod sink;
mod xlsbfix;
mod xlscrypt;
mod xlsfmt;

use std::collections::VecDeque;
use std::fmt;
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::mpsc::{Receiver, sync_channel};
use std::thread;

use hoppin_encoding::LangHint;
use serde::Serialize;

pub use cell::Cell;
pub use inspect::{ExcelInspection, inspect};
pub use layout::MergedCells;
pub use range::CellRange;
pub use sink::{XlsxOptions, XlsxSink};
pub use sniff::{FileFormat, sniff_path};
pub use source::{ExcelSource, SheetSelection};

/// Which worksheet to read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SheetRef {
    Name(String),
    /// 1-based position.
    Index(usize),
}

impl FromStr for SheetRef {
    type Err = String;

    /// A number is a 1-based position, anything else a sheet name.
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        if s.is_empty() {
            return Err("empty sheet name".into());
        }
        Ok(match s.parse::<usize>() {
            Ok(0) => return Err("sheet positions start at 1".into()),
            Ok(i) => SheetRef::Index(i),
            Err(_) => SheetRef::Name(s.to_string()),
        })
    }
}

/// Where the column names are.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HeaderRow {
    /// The first row that looks like a header (all text, at least half as
    /// wide as the table); title rows above it are skipped. When no row
    /// qualifies, there is no header.
    #[default]
    Auto,
    /// This 1-based row; rows above it are skipped.
    Row(u32),
    /// No header: columns are named `column_1`, `column_2`, ...
    None,
}

impl FromStr for HeaderRow {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "auto" => Ok(HeaderRow::Auto),
            "none" | "no" => Ok(HeaderRow::None),
            _ => match s.parse::<u32>() {
                Ok(0) | Err(_) => Err(format!(
                    "header row must be auto, none or a row number (1, 2, ...), not `{s}`"
                )),
                Ok(n) => Ok(HeaderRow::Row(n)),
            },
        }
    }
}

/// Options for [`ExcelReader`].
#[derive(Clone, Default)]
pub struct ExcelOptions {
    /// Use Calamine directly for XLSX files instead of the default row reader.
    pub xlsx_calamine: bool,
    /// `None`: the first sheet.
    pub sheet: Option<SheetRef>,
    pub header: HeaderRow,
    /// Code page for old `.xls` files whose `CODEPAGE` record is missing or
    /// wrong (e.g. 932 for Japanese, 936 Simplified Chinese, 949 Korean,
    /// 950 Traditional Chinese).
    pub xls_codepage: Option<u16>,
    /// Expected language, for HTML / CSV files without a declared encoding.
    pub lang: Option<LangHint>,
    /// Stop with an error after this many non-empty cells (protects against
    /// files that expand to far more data than expected).
    pub max_cells: Option<u64>,
    /// Password of an encrypted `.xlsx` / `.xlsm` / `.xlsb` workbook.
    pub password: Option<Password>,
    /// Rows making up the header (default 1). With more, the names are
    /// joined with `_`, and a blank cell in an upper row takes the text to
    /// its left (a heading over several columns), e.g. `売上_数量`.
    pub header_rows: u32,
    /// First data row (1-based); rows between the header and this row are
    /// skipped.
    pub data_start: Option<u32>,
    pub merged: MergedCells,
    /// Leave out hidden rows and columns (`.xlsx`, `.xlsm`, `.xls`).
    pub skip_hidden: bool,
    /// Refuse sheets whose format must be read whole (`.xls`, `.ods`,
    /// encrypted workbooks) when that is estimated to need more memory than
    /// this many bytes. `.xlsx` and `.xlsb` are streamed and not limited.
    pub max_memory: Option<u64>,
    /// Read only these cells (`B3:F200`). The header is looked for inside
    /// the range; row numbers stay those of the sheet.
    pub range: Option<CellRange>,
    /// Read a whole number whose format is only zeros (`000000`) as text
    /// with the zeros Excel shows (`.xlsx` / `.xlsm`).
    pub zero_padded_text: bool,
}

// Written by hand so that `range` shows only when set: `replace` keeps
// this text in its load fingerprint, which must not change for files
// read as before.
impl fmt::Debug for ExcelOptions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut d = f.debug_struct("ExcelOptions");
        d.field("sheet", &self.sheet)
            .field("header", &self.header)
            .field("xls_codepage", &self.xls_codepage)
            .field("lang", &self.lang)
            .field("max_cells", &self.max_cells)
            .field("password", &self.password)
            .field("header_rows", &self.header_rows)
            .field("data_start", &self.data_start)
            .field("merged", &self.merged)
            .field("skip_hidden", &self.skip_hidden)
            .field("max_memory", &self.max_memory);
        if self.xlsx_calamine {
            d.field("xlsx_calamine", &true);
        }
        if let Some(r) = &self.range {
            d.field("range", r);
        }
        if self.zero_padded_text {
            d.field("zero_padded_text", &true);
        }
        d.finish()
    }
}

/// A workbook password. Its `Debug` output hides the text.
#[derive(Clone, PartialEq, Eq)]
pub struct Password(pub String);

impl fmt::Debug for Password {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Password(***)")
    }
}

/// Errors while reading a workbook.
#[derive(Debug)]
pub enum ExcelError {
    Io(std::io::Error),
    /// The workbook is password-protected.
    Encrypted,
    /// The password given for an encrypted workbook is wrong.
    WrongPassword,
    /// A format Hoppin can't read (yet).
    Unsupported(String),
    SheetNotFound {
        wanted: String,
        available: Vec<String>,
    },
    TooManyCells(u64),
    /// Reading the sheet would need more memory than allowed.
    TooLarge {
        /// Estimated bytes.
        needed: u64,
        limit: u64,
    },
    /// An option this format doesn't support.
    OptionUnsupported(String),
    /// Any other read error, with the reader's message.
    Read(String),
}

impl fmt::Display for ExcelError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ExcelError::Io(e) => write!(f, "{e}"),
            ExcelError::Encrypted => f.write_str(
                "the workbook is password-protected; give its password (hoppin: --password-env VAR)",
            ),
            ExcelError::WrongPassword => f.write_str("wrong password for the encrypted workbook"),
            ExcelError::Unsupported(what) => write!(f, "unsupported file: {what}"),
            ExcelError::SheetNotFound { wanted, available } => write!(
                f,
                "sheet {wanted} not found; sheets: {}",
                available.join(", ")
            ),
            ExcelError::TooManyCells(n) => write!(
                f,
                "more than {n} non-empty cells; raise the limit if the file is expected to be this large"
            ),
            ExcelError::TooLarge { needed, limit } => write!(
                f,
                "reading this sheet needs about {} of memory (this format is read whole), over the limit of {}; \
                 raise the limit (hoppin: --max-memory) or save the file as .xlsx, which is streamed",
                mem_size(*needed),
                mem_size(*limit)
            ),
            ExcelError::OptionUnsupported(what) => f.write_str(what),
            ExcelError::Read(e) => f.write_str(e),
        }
    }
}

impl std::error::Error for ExcelError {}

fn mem_size(n: u64) -> String {
    match n {
        n if n >= 1 << 30 => format!("{:.1} GB", n as f64 / f64::from(1u32 << 30)),
        n if n >= 1 << 20 => format!("{} MB", n.div_ceil(1 << 20)),
        n => format!("{} KB", n.div_ceil(1 << 10)),
    }
}

impl From<std::io::Error> for ExcelError {
    fn from(e: std::io::Error) -> Self {
        ExcelError::Io(e)
    }
}

/// What the reader found out about the file and the sheet.
#[derive(Debug, Clone, Serialize)]
pub struct SheetInfo {
    pub file: PathBuf,
    pub format: FileFormat,
    /// The file's extension, when it claims a different format (an `.xls`
    /// file that is really HTML).
    pub disguised_as: Option<String>,
    pub sheets: Vec<String>,
    pub sheet: String,
    /// The workbook uses the 1904 date system (old Mac Excel).
    pub date1904: bool,
    /// 1-based row of the header, if any (the first one when the header has
    /// several rows).
    pub header_row: Option<u32>,
    /// Formula cells saved without a calculated value: they read as empty.
    /// Known for `.xlsx` when layout options are used, and in `inspect`.
    pub formulas_without_value: Option<u64>,
    pub headers: Vec<String>,
}

/// A data row.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    /// 1-based row in the sheet.
    pub row: u32,
    /// One cell per column. A row can be wider than the header when cells
    /// lie to the right of the header's last column.
    pub cells: Vec<Cell>,
}

pub(crate) enum Msg {
    Meta {
        sheets: Vec<String>,
        sheet: String,
        date1904: bool,
        layout: Option<layout::Layout>,
    },
    /// 0-based row, cells from column 0. Only between the producer's
    /// functions and [`produce::Tx`], which sends them as `Rows`.
    Row(u32, Vec<Cell>),
    /// Rows in order, as [`Msg::Row`].
    Rows(Vec<(u32, Vec<Cell>)>),
    Err(ExcelError),
}

/// Rows read before deciding where the header is.
const HEADER_SAMPLE_ROWS: usize = 30;

/// Streaming reader for one worksheet. Iterate it to get data rows; fully
/// empty rows are skipped.
pub struct ExcelReader {
    info: SheetInfo,
    rx: Receiver<Msg>,
    pending: VecDeque<Row>,
    /// Rows received from the producer and not pulled yet.
    incoming: std::vec::IntoIter<(u32, Vec<Cell>)>,
    done: bool,
    cells: u64,
    max_cells: Option<u64>,
    encrypted: bool,
    merge_fill: Option<layout::MergeFill>,
    hidden_rows: std::collections::HashSet<u32>,
    hidden_cols: Vec<u32>,
    /// 1-based; earlier rows are skipped once the header is found.
    data_start: u32,
    range: Option<CellRange>,
}

/// Refuses an oversized `EncryptionInfo` stream before it is parsed as XML
/// (RUSTSEC-2026-0194 and -0195 in the parser that `office-crypto` uses).
/// Real ones are a few KiB.
fn check_encryption_info(path: &Path) -> Result<(), ExcelError> {
    const LIMIT: u64 = 64 * 1024;
    let file = cfb::open(path)?;
    match file.entry("/EncryptionInfo") {
        Ok(entry) if entry.len() > LIMIT => Err(ExcelError::Unsupported(
            "this workbook's encryption header (too large)".into(),
        )),
        _ => Ok(()),
    }
}

/// Decrypts an encrypted OOXML workbook in memory and tells what it holds.
fn decrypt(path: &Path, password: Option<&Password>) -> Result<(FileFormat, Vec<u8>), ExcelError> {
    let Some(Password(password)) = password else {
        return Err(ExcelError::Encrypted);
    };
    check_encryption_info(path)?;
    let bytes = office_crypto::decrypt_from_file(path, password).map_err(|e| match e {
        office_crypto::DecryptError::IoError(e) => ExcelError::Io(e),
        office_crypto::DecryptError::Unimplemented(what) => {
            ExcelError::Unsupported(format!("this kind of workbook encryption ({what})"))
        }
        other => ExcelError::Read(format!("can't decrypt the workbook: {other}")),
    })?;
    // The decryption doesn't check the password; a wrong one gives bytes
    // that are not a zip package.
    if !bytes.starts_with(b"PK\x03\x04") {
        return Err(ExcelError::WrongPassword);
    }
    match sniff::sniff_zip(std::io::Cursor::new(&bytes)) {
        f @ (FileFormat::Xlsx | FileFormat::Xlsb) => Ok((f, bytes)),
        other => Err(ExcelError::Unsupported(format!(
            "encrypted {} package",
            other.name()
        ))),
    }
}

impl ExcelReader {
    pub fn open(path: impl AsRef<Path>, options: ExcelOptions) -> Result<ExcelReader, ExcelError> {
        let path = path.as_ref().to_path_buf();
        let mut format = sniff_path(&path)?;
        let mut decrypted = None;
        match format {
            FileFormat::EncryptedOoxml => {
                // The encrypted file, the decrypted package and Calamine's
                // reading of it are in memory together.
                produce::check_memory(&options, std::fs::metadata(&path)?.len().saturating_mul(3))?;
                let (inner, bytes) = decrypt(&path, options.password.as_ref())?;
                format = inner;
                decrypted = Some(bytes);
            }
            FileFormat::OldBiff => {
                return Err(ExcelError::Unsupported(
                    "Excel 2.x-4.0 worksheet (BIFF2-4); open it in Excel or LibreOffice and save as .xlsx"
                        .into(),
                ));
            }
            FileFormat::Unknown => {
                return Err(ExcelError::Unsupported(
                    "not a spreadsheet, HTML table or delimited text file".into(),
                ));
            }
            _ => {}
        }
        let encrypted = decrypted.is_some()
            || format == FileFormat::Xls
                && std::fs::File::open(&path)
                    .map(|f| xlscrypt::is_encrypted(std::io::BufReader::new(f)))
                    .unwrap_or(false);
        // Bounded: the producer runs at most two batches (256 rows) ahead.
        let (tx, rx) = sync_channel::<Msg>(2);
        let (p, o) = (path.clone(), options.clone());
        thread::Builder::new()
            .name("hoppin-excel".into())
            .spawn(move || {
                let tx = produce::Tx::new(tx);
                match decrypted {
                    Some(bytes) => produce::run_decrypted(bytes, format, &o, &tx),
                    None => produce::run(&p, format, &o, &tx),
                }
            })
            .map_err(ExcelError::Io)?;
        let (sheets, sheet, date1904, layout) = match rx.recv() {
            Ok(Msg::Meta {
                sheets,
                sheet,
                date1904,
                layout,
            }) => (sheets, sheet, date1904, layout.unwrap_or_default()),
            Ok(Msg::Err(e)) => return Err(e),
            Ok(Msg::Row(..) | Msg::Rows(_)) | Err(_) => {
                return Err(ExcelError::Read("the reader stopped unexpectedly".into()));
            }
        };
        let mut reader = ExcelReader {
            info: SheetInfo {
                disguised_as: format.disguised_as(&path),
                file: path,
                format,
                sheets,
                sheet,
                date1904,
                header_row: None,
                formulas_without_value: (layout.formulas_without_value > 0
                    || format == FileFormat::Xlsx && wants_layout(&options))
                .then_some(layout.formulas_without_value),
                headers: Vec::new(),
            },
            rx,
            pending: VecDeque::new(),
            incoming: Vec::new().into_iter(),
            done: false,
            cells: 0,
            max_cells: options.max_cells,
            encrypted,
            merge_fill: (options.merged == MergedCells::Fill)
                .then(|| layout::MergeFill::new(layout.merged)),
            hidden_rows: if options.skip_hidden {
                layout.hidden_rows
            } else {
                Default::default()
            },
            hidden_cols: if options.skip_hidden {
                layout.hidden_cols
            } else {
                Vec::new()
            },
            data_start: 0,
            range: options.range,
        };
        reader.find_header(options.header, options.header_rows.max(1))?;
        if let Some(start) = options.data_start {
            reader.data_start = start;
            reader.pending.retain(|r| r.row >= start);
        }
        Ok(reader)
    }

    /// Whether the workbook was encrypted (and decrypted with the password).
    pub fn was_encrypted(&self) -> bool {
        self.encrypted
    }

    pub fn info(&self) -> &SheetInfo {
        &self.info
    }

    pub fn headers(&self) -> &[String] {
        &self.info.headers
    }

    /// Next non-empty row from the producer.
    fn pull(&mut self) -> Result<Option<Row>, ExcelError> {
        while !self.done {
            let msg = match self.incoming.next() {
                Some((r, cells)) => Ok(Msg::Row(r, cells)),
                None => self.rx.recv(),
            };
            match msg {
                Ok(Msg::Rows(rows)) => self.incoming = rows.into_iter(),
                Ok(Msg::Row(r, mut cells)) => {
                    if let Some(fill) = self.merge_fill.as_mut() {
                        fill.apply(r, &mut cells);
                    }
                    if let Some(range) = &self.range {
                        if range.ends_before(r + 1) {
                            self.done = true;
                            break;
                        }
                        if !range.has_row(r + 1) {
                            continue;
                        }
                        if let Some(last) = range.last_col {
                            cells.truncate(last as usize + 1);
                        }
                    }
                    if r + 1 < self.data_start || self.hidden_rows.contains(&r) {
                        continue;
                    }
                    layout::drop_columns(&mut cells, &self.hidden_cols);
                    if let Some(range) = &self.range
                        && range.first_col > 0
                    {
                        // Hidden columns left of the range are gone already.
                        let hidden_left = self
                            .hidden_cols
                            .iter()
                            .take_while(|&&c| c < range.first_col)
                            .count();
                        let skip = (range.first_col as usize - hidden_left).min(cells.len());
                        cells.drain(..skip);
                    }
                    while cells.last().is_some_and(Cell::is_null) {
                        cells.pop();
                    }
                    if cells.is_empty() {
                        continue;
                    }
                    self.cells += cells.iter().filter(|c| !c.is_null()).count() as u64;
                    if let Some(max) = self.max_cells
                        && self.cells > max
                    {
                        self.done = true;
                        return Err(ExcelError::TooManyCells(max));
                    }
                    return Ok(Some(Row { row: r + 1, cells }));
                }
                Ok(Msg::Err(e)) => {
                    self.done = true;
                    return Err(e);
                }
                Ok(Msg::Meta { .. }) => {}
                Err(_) => self.done = true,
            }
        }
        Ok(None)
    }

    fn fill_sample(&mut self, sample: &mut Vec<Row>) -> Result<(), ExcelError> {
        while sample.len() < HEADER_SAMPLE_ROWS {
            match self.pull()? {
                Some(r) => sample.push(r),
                None => break,
            }
        }
        Ok(())
    }

    fn find_header(&mut self, mode: HeaderRow, rows: u32) -> Result<(), ExcelError> {
        let mut sample = Vec::new();
        // (1-based row, cells) of the header's first row.
        let first: Option<(u32, Vec<Cell>)> = match mode {
            HeaderRow::Row(n) => {
                let mut cells = Vec::new();
                while let Some(r) = self.pull()? {
                    if r.row < n {
                        continue;
                    }
                    if r.row == n {
                        cells = r.cells;
                    } else {
                        // The header row itself is empty.
                        sample.push(r);
                    }
                    break;
                }
                self.fill_sample(&mut sample)?;
                Some((n, cells))
            }
            HeaderRow::None => {
                self.fill_sample(&mut sample)?;
                None
            }
            HeaderRow::Auto => {
                self.fill_sample(&mut sample)?;
                let width = sample.iter().map(non_null).max().unwrap_or(0);
                let need = if width >= 2 {
                    width.div_ceil(2).max(2)
                } else {
                    1
                };
                let pos = sample.iter().position(|r| {
                    non_null(r) >= need
                        && r.cells
                            .iter()
                            .all(|c| matches!(c, Cell::Null | Cell::Text(_)))
                        && !one_text_repeated(r)
                });
                match pos {
                    // A lone text row with nothing below it is data, not a header.
                    Some(i) if i + 1 < sample.len() || width >= 2 => {
                        let header = sample.remove(i);
                        sample.drain(..i);
                        Some((header.row, header.cells))
                    }
                    _ => None,
                }
            }
        };
        match first {
            Some((n, cells)) => {
                let mut parts = vec![cells];
                let last = n + rows - 1;
                while sample.first().is_some_and(|r| r.row <= last) {
                    let r = sample.remove(0);
                    // Rows in between that are empty never arrive.
                    parts.resize((r.row - n) as usize, Vec::new());
                    parts.push(r.cells);
                }
                let cols = sample
                    .iter()
                    .map(|r| r.cells.len())
                    .chain(parts.iter().map(Vec::len))
                    .max()
                    .unwrap_or(0);
                self.info.header_row = Some(n);
                let fill_left = self.merge_fill.is_none();
                self.info.headers = make_names(&combine_header(parts, fill_left), cols);
            }
            None => {
                let cols = sample.iter().map(|r| r.cells.len()).max().unwrap_or(0);
                self.info.headers = make_names(&[], cols);
            }
        }
        self.pending.extend(sample);
        Ok(())
    }

    /// The next data row, or `None` at the end of the sheet.
    pub fn next_row(&mut self) -> Result<Option<Row>, ExcelError> {
        if let Some(r) = self.pending.pop_front() {
            return Ok(Some(r));
        }
        self.pull()
    }
}

impl Iterator for ExcelReader {
    type Item = Result<Row, ExcelError>;

    fn next(&mut self) -> Option<Self::Item> {
        self.next_row().transpose()
    }
}

/// Whether the options need the sheet layout (merged ranges, hidden rows).
pub(crate) fn wants_layout(o: &ExcelOptions) -> bool {
    o.merged == MergedCells::Fill || o.skip_hidden
}

/// One header from several header rows: per column, the texts of the rows
/// joined with `_` (repeats and blanks left out). With `fill_left`, a blank
/// cell in an upper row takes the text to its left, for a heading written
/// once over several columns.
fn combine_header(mut parts: Vec<Vec<Cell>>, fill_left: bool) -> Vec<Cell> {
    if parts.len() == 1 {
        return parts.pop().unwrap_or_default();
    }
    let width = parts.iter().map(Vec::len).max().unwrap_or(0);
    let upper = parts.len() - 1;
    for row in parts.iter_mut().take(upper) {
        row.resize(width, Cell::Null);
        if fill_left {
            for i in 1..width {
                if row[i].is_null() {
                    row[i] = row[i - 1].clone();
                }
            }
        }
    }
    (0..width)
        .map(|i| {
            let mut names: Vec<String> = Vec::new();
            for row in &parts {
                let t = row.get(i).map(Cell::to_text).unwrap_or_default();
                let t = t.split_whitespace().collect::<Vec<_>>().join(" ");
                if !t.is_empty() && names.last() != Some(&t) {
                    names.push(t);
                }
            }
            if names.is_empty() {
                Cell::Null
            } else {
                Cell::Text(names.join("_"))
            }
        })
        .collect()
}

/// A row whose cells all hold the same text, like a merged title filled
/// across the table: not a header.
fn one_text_repeated(r: &Row) -> bool {
    let mut texts = r.cells.iter().filter(|c| !c.is_null());
    let Some(first) = texts.next() else {
        return false;
    };
    let mut n = 1;
    for t in texts {
        if t != first {
            return false;
        }
        n += 1;
    }
    n >= 2
}

fn non_null(r: &Row) -> usize {
    r.cells.iter().filter(|c| !c.is_null()).count()
}

/// Column names from header cells: trimmed, line breaks and runs of spaces
/// become one space, empty names become `column_N`, duplicates get `_2`,
/// `_3`, ... CJK names are kept as they are.
fn make_names(cells: &[Cell], width: usize) -> Vec<String> {
    let mut names: Vec<String> = Vec::with_capacity(width);
    for i in 0..width.max(cells.len()) {
        let raw = cells.get(i).map(Cell::to_text).unwrap_or_default();
        let mut name = raw.split_whitespace().collect::<Vec<_>>().join(" ");
        if name.is_empty() {
            name = format!("column_{}", i + 1);
        }
        let mut candidate = name.clone();
        let mut n = 2;
        while names.contains(&candidate) {
            candidate = format!("{name}_{n}");
            n += 1;
        }
        names.push(candidate);
    }
    names
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        let cells = vec![
            Cell::Text(" 売上\n金額 ".into()),
            Cell::Null,
            Cell::Text("得意先".into()),
            Cell::Text("得意先".into()),
        ];
        assert_eq!(
            make_names(&cells, 5),
            vec!["売上 金額", "column_2", "得意先", "得意先_2", "column_5"]
        );
    }

    #[test]
    fn options() {
        assert_eq!("2".parse::<SheetRef>(), Ok(SheetRef::Index(2)));
        assert_eq!(
            "売上".parse::<SheetRef>(),
            Ok(SheetRef::Name("売上".into()))
        );
        assert!("0".parse::<SheetRef>().is_err());
        assert_eq!("3".parse::<HeaderRow>(), Ok(HeaderRow::Row(3)));
        assert_eq!("none".parse::<HeaderRow>(), Ok(HeaderRow::None));
        assert!("0".parse::<HeaderRow>().is_err());
    }
}

#[cfg(test)]
mod encryption_info_tests {
    use std::io::Write as _;

    #[test]
    fn an_oversized_encryption_header_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        for (size, ok) in [(2 * 1024, true), (100 * 1024, false)] {
            let path = dir.path().join(format!("{size}.xlsx"));
            let mut file = cfb::create(&path).unwrap();
            let mut stream = file.create_stream("/EncryptionInfo").unwrap();
            stream.write_all(&vec![0; size]).unwrap();
            drop(stream);
            file.flush().unwrap();
            assert_eq!(super::check_encryption_info(&path).is_ok(), ok);
        }
    }
}
