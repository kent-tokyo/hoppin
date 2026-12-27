//! Reads one worksheet on a background thread and sends its rows to the
//! [`ExcelReader`](crate::ExcelReader) through a bounded channel. This keeps
//! the reader pull-based while Calamine's streaming cell readers borrow the
//! workbook.

use std::cell::RefCell;
use std::fs::{self, File};
use std::io::{BufReader, Cursor, Read, Seek};
use std::path::Path;
use std::sync::mpsc::SyncSender;

use calamine::{
    Data, DataRef, ExcelDateTime, Ods, Reader, Xls, XlsOptions, Xlsb, Xlsx, open_workbook,
};
use elixcee::reader::rows::{self, CellMeta, RowReader, RowReaderOptions};
use elixcee::reader::{ReadLimits, SheetCell};
use hoppin_core::date::{parse_date, parse_timestamp};
use hoppin_csv::{CsvOptions, CsvReader, HeaderMode};

use crate::cell::{Cell, is_midnight, serial_to_timestamp, time_text};
use crate::layout::{self, Layout};
use crate::numfmt::{FormatKind, builtin_kind, classify, zero_width};
use crate::{
    ExcelError, ExcelOptions, FileFormat, Msg, SheetRef, html, ssml, wants_layout, xlscrypt, xlsfmt,
};

/// Fails when `needed` bytes are over the memory limit.
/// Rows sent to the reader at a time. One message per row made the two
/// threads wake each other for every row.
pub(crate) const BATCH_ROWS: usize = 128;

/// The producer's end of the channel: rows are sent in batches of
/// [`BATCH_ROWS`]; `Meta` and `Err` go out at once, after the rows before
/// them. Whatever is left is sent when it is dropped.
pub(crate) struct Tx {
    inner: SyncSender<Msg>,
    rows: RefCell<Vec<(u32, Vec<Cell>)>>,
}

impl Tx {
    pub(crate) fn new(inner: SyncSender<Msg>) -> Tx {
        Tx {
            inner,
            rows: RefCell::new(Vec::new()),
        }
    }

    /// `Err` when the reader is gone.
    pub(crate) fn send(&self, msg: Msg) -> Result<(), ()> {
        match msg {
            Msg::Row(r, cells) => {
                let full = {
                    let mut rows = self.rows.borrow_mut();
                    rows.push((r, cells));
                    rows.len() >= BATCH_ROWS
                };
                if full { self.flush() } else { Ok(()) }
            }
            other => {
                self.flush()?;
                self.inner.send(other).map_err(|_| ())
            }
        }
    }

    fn flush(&self) -> Result<(), ()> {
        let rows = std::mem::take(&mut *self.rows.borrow_mut());
        if rows.is_empty() {
            return Ok(());
        }
        self.inner.send(Msg::Rows(rows)).map_err(|_| ())
    }
}

impl Drop for Tx {
    fn drop(&mut self) {
        let _ = self.flush();
    }
}

pub(crate) fn check_memory(options: &ExcelOptions, needed: u64) -> Result<(), ExcelError> {
    match options.max_memory {
        Some(limit) if needed > limit => Err(ExcelError::TooLarge { needed, limit }),
        _ => Ok(()),
    }
}

fn layout_unsupported(options: &ExcelOptions, format: &str) -> Result<(), ExcelError> {
    if wants_layout(options) {
        return Err(ExcelError::OptionUnsupported(format!(
            "merged-cell fill and skipping hidden rows/columns are not supported for {format} files yet"
        )));
    }
    Ok(())
}

pub(crate) fn run(path: &Path, format: FileFormat, options: &ExcelOptions, tx: &Tx) {
    let result = match format {
        FileFormat::Xlsx => xlsx(path, options, tx),
        FileFormat::Xlsb => xlsb(path, options, tx),
        FileFormat::Xls => xls(path, options, tx),
        FileFormat::Ods => ods(path, options, tx),
        FileFormat::Html => html_file(path, options, tx),
        FileFormat::SpreadsheetMl2003 => ssml_file(path, options, tx),
        FileFormat::Text => text_file(path, options, tx),
        FileFormat::EncryptedOoxml | FileFormat::OldBiff | FileFormat::Unknown => {
            Err(ExcelError::Unsupported(format.name().into()))
        }
    };
    if let Err(e) = result {
        let _ = tx.send(Msg::Err(e));
    }
}

/// Error from Calamine, with password protection recognised.
fn read_err(e: impl std::fmt::Display) -> ExcelError {
    let msg = e.to_string();
    if msg.to_ascii_lowercase().contains("password") {
        ExcelError::Encrypted
    } else {
        ExcelError::Read(msg)
    }
}

pub(crate) fn pick_sheet(
    names: &[String],
    wanted: Option<&SheetRef>,
) -> Result<String, ExcelError> {
    let not_found = |w: String| ExcelError::SheetNotFound {
        wanted: w,
        available: names.to_vec(),
    };
    match wanted {
        None => names
            .first()
            .cloned()
            .ok_or_else(|| ExcelError::Read("the workbook has no sheets".into())),
        Some(SheetRef::Index(i)) => names
            .get(i - 1)
            .cloned()
            .ok_or_else(|| not_found(format!("#{i}"))),
        Some(SheetRef::Name(n)) => names
            .iter()
            .find(|s| *s == n)
            .or_else(|| {
                names
                    .iter()
                    .find(|s| s.trim().eq_ignore_ascii_case(n.trim()))
            })
            .cloned()
            .ok_or_else(|| not_found(format!("`{n}`"))),
    }
}

/// Sends `Meta`. Returns false when the reader is gone.
fn meta(tx: &Tx, sheets: Vec<String>, sheet: &str, date1904: bool, layout: Option<Layout>) -> bool {
    tx.send(Msg::Meta {
        sheets,
        sheet: sheet.to_string(),
        date1904,
        layout,
    })
    .is_ok()
}

/// Collects cells arriving in row order into rows.
struct RowBuilder<'a> {
    tx: &'a Tx,
    row: Option<u32>,
    cells: Vec<Cell>,
}

impl<'a> RowBuilder<'a> {
    fn new(tx: &'a Tx) -> Self {
        RowBuilder {
            tx,
            row: None,
            cells: Vec::new(),
        }
    }

    /// Returns false when the reader is gone.
    fn push(&mut self, row: u32, col: u32, cell: Cell) -> bool {
        if self.row != Some(row) && !self.flush() {
            return false;
        }
        self.row = Some(row);
        let col = col as usize;
        if col >= self.cells.len() {
            self.cells.resize(col + 1, Cell::Null);
        }
        self.cells[col] = cell;
        true
    }

    fn flush(&mut self) -> bool {
        match self.row.take() {
            Some(r) => self
                .tx
                .send(Msg::Row(r, std::mem::take(&mut self.cells)))
                .is_ok(),
            None => true,
        }
    }
}

/// A date/time serial as a cell, using the number format when known.
fn from_serial(serial: f64, kind: Option<FormatKind>, date1904: bool) -> Cell {
    if kind == Some(FormatKind::Duration) {
        return Cell::Text(duration_text(serial));
    }
    let Some(ts) = serial_to_timestamp(serial, date1904) else {
        return Cell::Float(serial);
    };
    match kind {
        Some(FormatKind::Time) => Cell::Text(time_text(&ts)),
        Some(FormatKind::Date) if is_midnight(&ts) => Cell::Date(ts.date),
        Some(FormatKind::Date | FormatKind::DateTime) => Cell::Timestamp(ts),
        // Format unknown (xls, xlsb): decide from the value.
        _ if serial < 1.0 => Cell::Text(time_text(&ts)),
        _ if is_midnight(&ts) => Cell::Date(ts.date),
        _ => Cell::Timestamp(ts),
    }
}

/// `[h]:mm:ss` text for an elapsed time in days.
fn duration_text(days: f64) -> String {
    let secs = (days * 86_400.0).round() as i64;
    let sign = if secs < 0 { "-" } else { "" };
    let s = secs.abs();
    format!("{sign}{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
}

fn from_excel_datetime(dt: &ExcelDateTime, kind: Option<FormatKind>, date1904: bool) -> Cell {
    if dt.is_duration() {
        return Cell::Text(duration_text(dt.as_f64()));
    }
    let kind = kind.filter(|k| k.is_date_or_time());
    from_serial(dt.as_f64(), kind, date1904)
}

fn from_iso(s: &str) -> Cell {
    let t = s.replace('T', " ");
    if let Some(d) = parse_date(&t) {
        return Cell::Date(d);
    }
    match parse_timestamp(&t) {
        Some(ts) if is_midnight(&ts) => Cell::Date(ts.date),
        Some(ts) => Cell::Timestamp(ts),
        None => Cell::Text(s.to_string()),
    }
}

fn number(f: f64, kind: Option<FormatKind>, date1904: bool) -> Cell {
    match kind {
        Some(k) if k.is_date_or_time() => from_serial(f, Some(k), date1904),
        _ => Cell::Float(f),
    }
}

fn convert_ref(v: &DataRef<'_>, kind: Option<FormatKind>, date1904: bool) -> Cell {
    match v {
        DataRef::Empty => Cell::Null,
        DataRef::Int(i) => match kind {
            Some(k) if k.is_date_or_time() => from_serial(*i as f64, Some(k), date1904),
            _ => Cell::Int(*i),
        },
        DataRef::Float(f) => number(*f, kind, date1904),
        DataRef::String(s) => text(s),
        DataRef::SharedString(s) => text(s),
        DataRef::Bool(b) => Cell::Bool(*b),
        DataRef::DateTime(dt) => from_excel_datetime(dt, kind, date1904),
        DataRef::DateTimeIso(s) => from_iso(s),
        DataRef::DurationIso(s) => Cell::Text(s.clone()),
        DataRef::Error(e) => Cell::Error(e.to_string()),
    }
}

fn convert(v: &Data, date1904: bool) -> Cell {
    match v {
        Data::Empty => Cell::Null,
        Data::Int(i) => Cell::Int(*i),
        Data::Float(f) => Cell::Float(*f),
        Data::String(s) => text(s),
        Data::Bool(b) => Cell::Bool(*b),
        Data::DateTime(dt) => from_excel_datetime(dt, None, date1904),
        Data::DateTimeIso(s) => from_iso(s),
        Data::DurationIso(s) => Cell::Text(s.clone()),
        Data::Error(e) => Cell::Error(e.to_string()),
    }
}

fn text(s: &str) -> Cell {
    if s.is_empty() {
        Cell::Null
    } else {
        Cell::Text(s.to_string())
    }
}

fn format_kind(nf: Option<&calamine::NumberFormat>) -> FormatKind {
    match nf {
        None => FormatKind::General,
        Some(n) if n.format_code.trim().is_empty() => n
            .format_id
            .and_then(builtin_kind)
            .unwrap_or(FormatKind::General),
        Some(n) => {
            let k = classify(&n.format_code);
            if k == FormatKind::General {
                n.format_id.and_then(builtin_kind).unwrap_or(k)
            } else {
                k
            }
        }
    }
}

/// Reads a workbook decrypted in memory (`.xlsx` or `.xlsb`).
pub(crate) fn run_decrypted(bytes: Vec<u8>, format: FileFormat, options: &ExcelOptions, tx: &Tx) {
    let cursor = Cursor::new(bytes.as_slice());
    let result = match format {
        FileFormat::Xlsx => xlsx_bytes(&bytes, options, tx, xlsx_engine(options)),
        FileFormat::Xlsb => Xlsb::new(cursor)
            .map_err(read_err)
            .and_then(|wb| xlsb_from(wb, options, tx)),
        _ => Err(ExcelError::Unsupported(format.name().into())),
    };
    if let Err(e) = result {
        let _ = tx.send(Msg::Err(e));
    }
}

/// Which library reads `.xlsx` cells: elixcee's row reader, with Calamine
/// as the fallback, or Calamine alone (tests compare the two).
#[derive(Clone, Copy, PartialEq)]
enum Engine {
    Rows,
    Calamine,
}

fn xlsx_engine(options: &ExcelOptions) -> Engine {
    if options.xlsx_calamine {
        Engine::Calamine
    } else {
        Engine::Rows
    }
}

fn xlsx(path: &Path, options: &ExcelOptions, tx: &Tx) -> Result<(), ExcelError> {
    xlsx_with(path, options, tx, xlsx_engine(options))
}

fn xlsx_with(
    path: &Path,
    options: &ExcelOptions,
    tx: &Tx,
    engine: Engine,
) -> Result<(), ExcelError> {
    let scan = |sheet: &str| layout::xlsx_layout(BufReader::new(File::open(path).ok()?), sheet);
    if engine == Engine::Rows {
        let names = || rows::sheet_names(path);
        let open = |sheet: &str| RowReader::open(path, Some(sheet), row_reader_options());
        if let Some(result) = xlsx_rows(names, open, options, tx, &scan) {
            return result;
        }
    }
    let wb: Xlsx<BufReader<File>> = open_workbook(path).map_err(read_err)?;
    xlsx_from(wb, options, tx, &scan)
}

/// [`xlsx_with`] for a workbook in memory (decrypted).
fn xlsx_bytes(
    bytes: &[u8],
    options: &ExcelOptions,
    tx: &Tx,
    engine: Engine,
) -> Result<(), ExcelError> {
    let scan = |sheet: &str| layout::xlsx_layout(Cursor::new(bytes), sheet);
    if engine == Engine::Rows {
        let names = || rows::sheet_names_from_reader(Cursor::new(bytes));
        let open =
            |sheet: &str| RowReader::open_bytes(bytes.to_vec(), Some(sheet), row_reader_options());
        if let Some(result) = xlsx_rows(names, open, options, tx, &scan) {
            return result;
        }
    }
    Xlsx::new(Cursor::new(bytes))
        .map_err(read_err)
        .and_then(|wb| xlsx_from(wb, options, tx, &scan))
}

/// elixcee's streaming reader without its size limits: the workbook is
/// streamed row by row, as Calamine's cell reader does.
fn row_reader_options() -> RowReaderOptions {
    RowReaderOptions {
        limits: ReadLimits {
            max_zip_entry_bytes: u64::MAX,
            max_zip_total_bytes: u64::MAX,
            max_xml_elements: usize::MAX,
            max_xml_attributes: usize::MAX,
            max_sheet_cells: usize::MAX,
            max_shared_strings: usize::MAX,
            max_shared_strings_bytes: usize::MAX,
            max_sheet_text_bytes: usize::MAX,
        },
        ..RowReaderOptions::default()
    }
}

/// Reads an `.xlsx` sheet with elixcee's row reader, which is faster than
/// Calamine's cell reader. `None` when it can't open the workbook: the
/// caller then reads with Calamine, which reports any error.
fn xlsx_rows(
    names: impl FnOnce() -> Result<Vec<String>, String>,
    open: impl FnOnce(&str) -> Result<RowReader, String>,
    options: &ExcelOptions,
    tx: &Tx,
    scan: &dyn Fn(&str) -> Option<Layout>,
) -> Option<Result<(), ExcelError>> {
    let names = names().ok()?;
    let sheet = match pick_sheet(&names, options.sheet.as_ref()) {
        Ok(sheet) => sheet,
        Err(e) => return Some(Err(e)),
    };
    let mut reader = open(&sheet).ok()?;
    Some(xlsx_rows_from(
        &mut reader,
        names,
        &sheet,
        options,
        tx,
        scan,
    ))
}

fn xlsx_rows_from(
    reader: &mut RowReader,
    names: Vec<String>,
    sheet: &str,
    options: &ExcelOptions,
    tx: &Tx,
    scan: &dyn Fn(&str) -> Option<Layout>,
) -> Result<(), ExcelError> {
    let date1904 = reader.date1904();
    let layout =
        if wants_layout(options) {
            Some(scan(sheet).ok_or_else(|| {
                ExcelError::Read(format!("can't read the layout of sheet `{sheet}`"))
            })?)
        } else {
            None
        };
    if !meta(tx, names, sheet, date1904, layout) {
        return Ok(());
    }
    // Number format of each style, classified once.
    let mut kinds: Vec<Option<StyleFormat>> = Vec::new();
    while let Some(row) = reader.next() {
        let row = row.map_err(read_err)?;
        let r = row.row.saturating_sub(1);
        let mut cells = Vec::with_capacity(row.cells.len());
        for (c, cell) in row.cells.into_iter().enumerate() {
            let meta = reader.row_meta().get(c).copied().unwrap_or_default();
            let style = meta.style as usize;
            if style >= kinds.len() {
                kinds.resize(style + 1, None);
            }
            let format = *kinds[style].get_or_insert_with(|| {
                let width = options
                    .zero_padded_text
                    .then(|| reader.number_format(meta.style))
                    .flatten()
                    .and_then(|f| f.code.and_then(zero_width));
                let kind = reader.number_format(meta.style).map(|f| {
                    let builtin = builtin_kind(f.id).unwrap_or(FormatKind::General);
                    match f.code {
                        Some(code) if !code.trim().is_empty() => match classify(code) {
                            FormatKind::General => builtin,
                            k => k,
                        },
                        _ => builtin,
                    }
                });
                StyleFormat {
                    kind,
                    date_style: reader.is_date_style(meta.style),
                    width,
                }
            });
            cells.push(match cell {
                None => Cell::Null,
                Some(v) => {
                    let cell =
                        convert_sheet_cell(v, meta, format.kind, format.date_style, date1904);
                    match format.width {
                        Some(width) => zero_padded(cell, width),
                        None => cell,
                    }
                }
            });
        }
        // Calamine sends no row without cells.
        if cells.is_empty() {
            continue;
        }
        if tx.send(Msg::Row(r, cells)).is_err() {
            return Ok(());
        }
    }
    Ok(())
}

/// What a cell style says about its numbers.
#[derive(Clone, Copy)]
struct StyleFormat {
    kind: Option<FormatKind>,
    date_style: bool,
    /// Digits of an all-zero format, when those are to be kept.
    width: Option<usize>,
}

/// `12` with a `000000` format as `000012`. Other values are left alone.
fn zero_padded(cell: Cell, width: usize) -> Cell {
    match cell {
        // Past 15 digits Excel no longer holds a whole number exactly.
        Cell::Float(f) if f >= 0.0 && f.fract() == 0.0 && f < 1e15 => {
            let digits = format!("{f:.0}");
            if digits.len() < width {
                Cell::Text(format!("{digits:0>width$}"))
            } else {
                Cell::Float(f)
            }
        }
        other => other,
    }
}

fn convert_sheet_cell(
    v: SheetCell,
    meta: CellMeta,
    kind: Option<FormatKind>,
    date_style: bool,
    date1904: bool,
) -> Cell {
    let number = |f: f64| match kind {
        Some(k) if k.is_date_or_time() => from_serial(f, Some(k), date1904),
        // A date format Hoppin doesn't classify: decide from the value.
        _ if date_style => from_serial(f, None, date1904),
        _ => Cell::Float(f),
    };
    match v {
        SheetCell::Integer(i) => number(i as f64),
        SheetCell::Float(f) => number(f),
        // Newer error codes (`#SPILL!`, `#CALC!`, ...) come back as text.
        SheetCell::Str(s) if meta.error => Cell::Error(s.into_string()),
        SheetCell::Str(s) if meta.iso_date => from_iso(&s),
        SheetCell::Str(s) => {
            if s.is_empty() {
                Cell::Null
            } else {
                Cell::Text(s.into_string())
            }
        }
        SheetCell::Bool(b) => Cell::Bool(b),
        SheetCell::Error(e) => Cell::Error(e.to_string()),
    }
}

fn xlsx_from<RS: Read + Seek>(
    mut wb: Xlsx<RS>,
    options: &ExcelOptions,
    tx: &Tx,
    scan: &dyn Fn(&str) -> Option<Layout>,
) -> Result<(), ExcelError> {
    let names = wb.sheet_names();
    let sheet = pick_sheet(&names, options.sheet.as_ref())?;
    let date1904 = wb.has_1904_epoch();
    let layout =
        if wants_layout(options) {
            Some(scan(&sheet).ok_or_else(|| {
                ExcelError::Read(format!("can't read the layout of sheet `{sheet}`"))
            })?)
        } else {
            None
        };
    if !meta(tx, names, &sheet, date1904, layout) {
        return Ok(());
    }
    let mut cells = wb.worksheet_cells_reader(&sheet).map_err(read_err)?;
    let kinds: Vec<FormatKind> = cells
        .styles()
        .iter()
        .map(|s| format_kind(s.number_format.as_ref()))
        .collect();
    let mut rows = RowBuilder::new(tx);
    while let Some((cell, style)) = cells.next_cell_with_style_id().map_err(read_err)? {
        let (r, c) = cell.get_position();
        let kind = kinds.get(style).copied();
        if !rows.push(r, c, convert_ref(cell.get_value(), kind, date1904)) {
            return Ok(());
        }
    }
    rows.flush();
    Ok(())
}

fn xlsb(path: &Path, options: &ExcelOptions, tx: &Tx) -> Result<(), ExcelError> {
    match open_workbook::<Xlsb<BufReader<File>>, _>(path) {
        Ok(wb) => xlsb_from(wb, options, tx),
        Err(e) => {
            // Sheet records in a layout Calamine doesn't expect: repair a
            // copy in memory and read that.
            let repaired = e
                .to_string()
                .contains("sheet relationship id")
                .then(|| repair_xlsb(path))
                .flatten();
            match repaired {
                Some(bytes) => {
                    let wb = Xlsb::new(Cursor::new(bytes)).map_err(read_err)?;
                    xlsb_from(wb, options, tx)
                }
                None => Err(read_err(e)),
            }
        }
    }
}

fn repair_xlsb(path: &Path) -> Option<Vec<u8>> {
    crate::xlsbfix::repair(BufReader::new(File::open(path).ok()?))
}

fn xlsb_from<RS: Read + Seek>(
    mut wb: Xlsb<RS>,
    options: &ExcelOptions,
    tx: &Tx,
) -> Result<(), ExcelError> {
    layout_unsupported(options, ".xlsb")?;
    let names = wb.sheet_names();
    let sheet = pick_sheet(&names, options.sheet.as_ref())?;
    let date1904 = wb.has_1904_epoch();
    if !meta(tx, names, &sheet, date1904, None) {
        return Ok(());
    }
    let mut cells = wb.worksheet_cells_reader(&sheet).map_err(read_err)?;
    let mut rows = RowBuilder::new(tx);
    while let Some(cell) = cells.next_cell().map_err(read_err)? {
        let (r, c) = cell.get_position();
        if !rows.push(r, c, convert_ref(cell.get_value(), None, date1904)) {
            return Ok(());
        }
    }
    rows.flush();
    Ok(())
}

fn send_range(tx: &Tx, range: &calamine::Range<Data>, date1904: bool) -> Result<(), ExcelError> {
    let Some((r0, c0)) = range.start() else {
        return Ok(());
    };
    for (i, row) in range.rows().enumerate() {
        let mut cells = vec![Cell::Null; c0 as usize];
        cells.extend(row.iter().map(|v| convert(v, date1904)));
        if tx.send(Msg::Row(r0 + i as u32, cells)).is_err() {
            break;
        }
    }
    Ok(())
}

fn xls(path: &Path, options: &ExcelOptions, tx: &Tx) -> Result<(), ExcelError> {
    // Calamine reads every sheet's cells when it opens the file.
    check_memory(options, fs::metadata(path)?.len().saturating_mul(4))?;
    let mut opts = XlsOptions::default();
    opts.force_codepage = options.xls_codepage;
    let raw = fs::read(path)?;
    let password = options.password.as_ref().map(|p| p.0.as_str());
    let bytes = xlscrypt::decrypt(raw.clone(), password)?.unwrap_or(raw);
    let mut wb = Xls::new_with_options(Cursor::new(bytes.as_slice()), opts).map_err(read_err)?;
    let names = wb.sheet_names();
    let sheet = pick_sheet(&names, options.sheet.as_ref())?;
    let date1904 = wb.has_1904_epoch();
    let index = names_index(&names, &sheet);
    let mut fmts = xlsfmt::read_from(
        Cursor::new(bytes.as_slice()),
        &sheet,
        index,
        options.xls_codepage,
    );
    if let Some((rows, cols)) = fmts.as_ref().and_then(|f| f.dims) {
        // The sheet's range is a dense rows x columns grid.
        let grid = u64::from(rows) * u64::from(cols) * size_of::<Data>() as u64;
        check_memory(options, fs::metadata(path)?.len().saturating_mul(4) + grid)?;
    }
    let layout = match fmts.as_mut() {
        Some(f) if wants_layout(options) => Some(std::mem::take(&mut f.layout)),
        None if wants_layout(options) => {
            return Err(ExcelError::OptionUnsupported(
                "can't read merged cells or hidden rows of this .xls file".into(),
            ));
        }
        _ => None,
    };
    if !meta(tx, names, &sheet, date1904, layout) {
        return Ok(());
    }
    let range = wb.worksheet_range(&sheet).map_err(read_err)?;
    let Some(fmts) = fmts else {
        return send_range(tx, &range, date1904);
    };
    let Some((r0, c0)) = range.start() else {
        return Ok(());
    };
    for (i, row) in range.rows().enumerate() {
        let r = r0 + i as u32;
        let mut cells = vec![Cell::Null; c0 as usize];
        cells.extend(row.iter().enumerate().map(|(j, v)| {
            let kind = fmts.kind(r, c0 + j as u32);
            xls_cell(v, kind, date1904)
        }));
        if tx.send(Msg::Row(r, cells)).is_err() {
            break;
        }
    }
    Ok(())
}

fn names_index(names: &[String], sheet: &str) -> usize {
    names.iter().position(|n| n == sheet).unwrap_or(0)
}

/// A `.xls` value with the format kind read from the BIFF records, which
/// overrides Calamine's own date-or-number decision.
fn xls_cell(v: &Data, kind: Option<FormatKind>, date1904: bool) -> Cell {
    match (v, kind) {
        (Data::DateTime(dt), Some(k)) if !dt.is_duration() && !k.is_date_or_time() => {
            Cell::Float(dt.as_f64())
        }
        (Data::DateTime(dt), Some(k)) if !dt.is_duration() => {
            from_serial(dt.as_f64(), Some(k), date1904)
        }
        (Data::Float(f), Some(k)) if k.is_date_or_time() => from_serial(*f, Some(k), date1904),
        (Data::Int(i), Some(k)) if k.is_date_or_time() => from_serial(*i as f64, Some(k), date1904),
        _ => convert(v, date1904),
    }
}

fn ods(path: &Path, options: &ExcelOptions, tx: &Tx) -> Result<(), ExcelError> {
    layout_unsupported(options, ".ods")?;
    check_memory(options, ods_estimate(path)?)?;
    let mut wb: Ods<BufReader<File>> = open_workbook(path).map_err(read_err)?;
    let names = wb.sheet_names();
    let sheet = pick_sheet(&names, options.sheet.as_ref())?;
    if !meta(tx, names, &sheet, false, None) {
        return Ok(());
    }
    let range = wb.worksheet_range(&sheet).map_err(read_err)?;
    send_range(tx, &range, false)
}

/// Memory to read an `.ods` file: its XML, parsed whole.
fn ods_estimate(path: &Path) -> Result<u64, ExcelError> {
    let mut zip = zip::ZipArchive::new(BufReader::new(File::open(path)?))
        .map_err(|e| ExcelError::Read(e.to_string()))?;
    let size = zip.by_name("content.xml").map(|f| f.size()).unwrap_or(0);
    Ok(size.saturating_mul(3))
}

fn html_file(path: &Path, options: &ExcelOptions, tx: &Tx) -> Result<(), ExcelError> {
    let bytes = fs::read(path)?;
    let (text, _) = html::decode_html(&bytes, options.lang);
    let names = vec!["table".to_string()];
    let sheet = pick_sheet(&names, options.sheet.as_ref())?;
    if !meta(tx, names, &sheet, false, None) {
        return Ok(());
    }
    for (i, row) in html::main_table(&text).into_iter().enumerate() {
        if tx.send(Msg::Row(i as u32, row)).is_err() {
            break;
        }
    }
    Ok(())
}

fn ssml_file(path: &Path, options: &ExcelOptions, tx: &Tx) -> Result<(), ExcelError> {
    let bytes = fs::read(path)?;
    let text = decode_xml(&bytes);
    let sheets = ssml::parse(&text).map_err(ExcelError::Read)?;
    let names: Vec<String> = sheets.iter().map(|s| s.name.clone()).collect();
    let sheet = pick_sheet(&names, options.sheet.as_ref())?;
    if !meta(tx, names, &sheet, false, None) {
        return Ok(());
    }
    if let Some(s) = sheets.into_iter().find(|s| s.name == sheet) {
        for (r, cells) in s.rows {
            if tx.send(Msg::Row(r, cells)).is_err() {
                break;
            }
        }
    }
    Ok(())
}

/// XML text in the encoding its declaration names (UTF-8 by default).
fn decode_xml(bytes: &[u8]) -> String {
    let head: String = bytes[..bytes.len().min(200)]
        .iter()
        .map(|&c| if c.is_ascii() { c as char } else { ' ' })
        .collect();
    let declared = head.find("encoding=").and_then(|i| {
        let rest = head[i + 9..].trim_start_matches(['"', '\'']);
        let name: String = rest
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
            .collect();
        name.parse::<hoppin_encoding::TextEncoding>().ok()
    });
    let enc = declared.map_or(encoding_rs::UTF_8, |e| e.codec());
    enc.decode(bytes).0.into_owned()
}

fn text_file(path: &Path, options: &ExcelOptions, tx: &Tx) -> Result<(), ExcelError> {
    let csv_options = CsvOptions {
        lang: options.lang,
        header: HeaderMode::No,
        null_values: vec![String::new()],
        ..CsvOptions::default()
    };
    let reader = CsvReader::open(path, csv_options)?;
    let names = vec!["text".to_string()];
    let sheet = pick_sheet(&names, options.sheet.as_ref())?;
    if !meta(tx, names, &sheet, false, None) {
        return Ok(());
    }
    for (i, row) in reader.enumerate() {
        let fields = match row? {
            hoppin_csv::Row::Good(r) => r.fields,
            hoppin_csv::Row::Bad(b) => b.fields,
        };
        let cells = fields.into_iter().map(|f| text(&f)).collect();
        if tx.send(Msg::Row(i as u32, cells)).is_err() {
            break;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    /// Everything the producer sends for one sheet, errors as text.
    fn produce(read: impl FnOnce(&Tx) -> Result<(), ExcelError>) -> String {
        let (inner, rx) = std::sync::mpsc::sync_channel(1 << 20);
        {
            let tx = Tx::new(inner);
            if let Err(e) = read(&tx) {
                let _ = tx.send(Msg::Err(e));
            }
        }
        let mut out = String::new();
        for msg in rx {
            match msg {
                Msg::Meta {
                    sheets,
                    sheet,
                    date1904,
                    layout,
                } => out.push_str(&format!(
                    "meta {sheets:?} {sheet} {date1904} {}\n",
                    layout.is_some()
                )),
                Msg::Row(r, cells) => out.push_str(&row_text(r, cells)),
                Msg::Rows(rows) => {
                    for (r, cells) in rows {
                        out.push_str(&row_text(r, cells));
                    }
                }
                Msg::Err(e) => out.push_str(&format!("error {e}\n")),
            }
        }
        out
    }

    /// A row without its trailing empty cells, and nothing for a row of
    /// empty cells: Calamine reports styled empty cells and formula cells
    /// without a cached value, elixcee doesn't. The reader drops trailing
    /// empty cells and empty rows either way, so outputs are the same.
    fn row_text(r: u32, mut cells: Vec<Cell>) -> String {
        while cells.last() == Some(&Cell::Null) {
            cells.pop();
        }
        if cells.is_empty() {
            return String::new();
        }
        format!("{r} {cells:?}\n")
    }

    /// elixcee's row reader gives the same cells as Calamine's cell reader
    /// on every `.xlsx` fixture, for each sheet, from a file and from memory.
    #[test]
    fn row_reader_matches_calamine() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/excel");
        let mut checked = 0;
        for entry in fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            if !name.ends_with(".xlsx") || name.starts_with("encrypted") {
                continue;
            }
            let bytes = fs::read(&path).unwrap();
            for sheet in 1..=4 {
                let options = ExcelOptions {
                    sheet: Some(SheetRef::Index(sheet)),
                    ..ExcelOptions::default()
                };
                let calamine = produce(|tx| xlsx_with(&path, &options, tx, Engine::Calamine));
                let rows = produce(|tx| xlsx_with(&path, &options, tx, Engine::Rows));
                assert_eq!(rows, calamine, "{name} sheet {sheet}");
                let in_memory = produce(|tx| xlsx_bytes(&bytes, &options, tx, Engine::Rows));
                assert_eq!(in_memory, calamine, "{name} sheet {sheet} from memory");
                checked += 1;
            }
        }
        assert!(checked >= 40, "{checked}");
    }

    /// What elixcee's row reader sends for one sheet of the file at `path`,
    /// failing the test if it leaves the sheet to Calamine.
    fn rows_only(path: &Path, sheet: &str) -> String {
        let options = ExcelOptions {
            sheet: Some(SheetRef::Name(sheet.into())),
            ..ExcelOptions::default()
        };
        produce(|tx| {
            xlsx_rows(
                || rows::sheet_names(path),
                |name| RowReader::open(path, Some(name), row_reader_options()),
                &options,
                tx,
                &|_| None,
            )
            .expect("read without Calamine")
        })
    }

    fn fixture(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/excel")
            .join(name)
    }

    /// Sheets whose names differ only in case are told apart.
    #[test]
    fn row_reader_reads_sheet_names_that_differ_in_case() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("case.xlsx");
        let source = File::open(fixture("monthly_sheets.xlsx")).unwrap();
        let mut from = zip::ZipArchive::new(source).unwrap();
        let mut to = zip::ZipWriter::new(File::create(&path).unwrap());
        for i in 0..from.len() {
            let mut part = from.by_index(i).unwrap();
            let name = part.name().unwrap().into_owned();
            let mut bytes = Vec::new();
            part.read_to_end(&mut bytes).unwrap();
            if name == "xl/workbook.xml" {
                bytes = String::from_utf8(bytes)
                    .unwrap()
                    .replace("name=\"2026-10\"", "name=\"Data\"")
                    .replace("name=\"2026-11\"", "name=\"data\"")
                    .into_bytes();
            }
            to.start_file(name, zip::write::SimpleFileOptions::default())
                .unwrap();
            std::io::Write::write_all(&mut to, &bytes).unwrap();
        }
        to.finish().unwrap();

        let (upper, lower) = (rows_only(&path, "Data"), rows_only(&path, "data"));
        assert_ne!(upper, lower);
        for (sheet, rows) in [("Data", upper), ("data", lower)] {
            let options = ExcelOptions {
                sheet: Some(SheetRef::Name(sheet.into())),
                ..ExcelOptions::default()
            };
            let calamine = produce(|tx| xlsx_with(&path, &options, tx, Engine::Calamine));
            assert_eq!(rows, calamine, "{sheet}");
        }
    }

    /// A Japanese file name unpacked from a Windows zip as CP932 bytes.
    #[cfg(target_os = "linux")]
    #[test]
    fn row_reader_opens_a_path_that_is_not_utf8() {
        use std::os::unix::ffi::OsStrExt;
        let dir = tempfile::tempdir().unwrap();
        let name = std::ffi::OsStr::from_bytes(b"\x94\x84\x8f\xe3.xlsx");
        let path = dir.path().join(name);
        fs::copy(fixture("ja_basic.xlsx"), &path).unwrap();
        let sheet = &rows::sheet_names(&path).unwrap()[0];
        assert_eq!(
            rows_only(&path, sheet),
            rows_only(&fixture("ja_basic.xlsx"), sheet)
        );
    }

    #[test]
    fn serial_cells() {
        assert_eq!(
            from_serial(43_586.0, Some(FormatKind::Date), false).to_text(),
            "2019-05-01"
        );
        assert_eq!(
            from_serial(46_327.375, Some(FormatKind::DateTime), false).to_text(),
            "2026-11-01 09:00:00"
        );
        assert_eq!(
            from_serial(0.375, Some(FormatKind::Time), false).to_text(),
            "09:00:00"
        );
        assert_eq!(
            from_serial(1.5, Some(FormatKind::Duration), false).to_text(),
            "36:00:00"
        );
        assert_eq!(
            number(43_586.0, Some(FormatKind::Number), false),
            Cell::Float(43_586.0)
        );
    }

    #[test]
    fn sheets() {
        let names = vec!["売上".to_string(), "Sheet2".to_string()];
        assert_eq!(pick_sheet(&names, None).unwrap(), "売上");
        assert_eq!(
            pick_sheet(&names, Some(&SheetRef::Index(2))).unwrap(),
            "Sheet2"
        );
        assert_eq!(
            pick_sheet(&names, Some(&SheetRef::Name("sheet2".into()))).unwrap(),
            "Sheet2"
        );
        assert!(pick_sheet(&names, Some(&SheetRef::Index(3))).is_err());
    }
}
