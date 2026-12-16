//! Reads one worksheet on a background thread and sends its rows to the
//! [`ExcelReader`](crate::ExcelReader) through a bounded channel. This keeps
//! the reader pull-based while Calamine's streaming cell readers borrow the
//! workbook.

use std::fs::{self, File};
use std::io::{BufReader, Cursor, Read, Seek};
use std::path::Path;
use std::sync::mpsc::SyncSender;

use calamine::{
    Data, DataRef, ExcelDateTime, Ods, Reader, Xls, XlsOptions, Xlsb, Xlsx, open_workbook,
};
use hoppin_core::date::{parse_date, parse_timestamp};
use hoppin_csv::{CsvOptions, CsvReader, HeaderMode};

use crate::cell::{Cell, is_midnight, serial_to_timestamp, time_text};
use crate::numfmt::{FormatKind, builtin_kind, classify};
use crate::{ExcelError, ExcelOptions, FileFormat, Msg, SheetRef, html, ssml, xlsfmt};

pub(crate) fn run(path: &Path, format: FileFormat, options: &ExcelOptions, tx: &SyncSender<Msg>) {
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

fn pick_sheet(names: &[String], wanted: Option<&SheetRef>) -> Result<String, ExcelError> {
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
fn meta(tx: &SyncSender<Msg>, sheets: Vec<String>, sheet: &str, date1904: bool) -> bool {
    tx.send(Msg::Meta {
        sheets,
        sheet: sheet.to_string(),
        date1904,
    })
    .is_ok()
}

/// Collects cells arriving in row order into rows.
struct RowBuilder<'a> {
    tx: &'a SyncSender<Msg>,
    row: Option<u32>,
    cells: Vec<Cell>,
}

impl<'a> RowBuilder<'a> {
    fn new(tx: &'a SyncSender<Msg>) -> Self {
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
pub(crate) fn run_decrypted(
    bytes: Vec<u8>,
    format: FileFormat,
    options: &ExcelOptions,
    tx: &SyncSender<Msg>,
) {
    let cursor = Cursor::new(bytes);
    let result = match format {
        FileFormat::Xlsx => Xlsx::new(cursor)
            .map_err(read_err)
            .and_then(|wb| xlsx_from(wb, options, tx)),
        FileFormat::Xlsb => Xlsb::new(cursor)
            .map_err(read_err)
            .and_then(|wb| xlsb_from(wb, options, tx)),
        _ => Err(ExcelError::Unsupported(format.name().into())),
    };
    if let Err(e) = result {
        let _ = tx.send(Msg::Err(e));
    }
}

fn xlsx(path: &Path, options: &ExcelOptions, tx: &SyncSender<Msg>) -> Result<(), ExcelError> {
    let wb: Xlsx<BufReader<File>> = open_workbook(path).map_err(read_err)?;
    xlsx_from(wb, options, tx)
}

fn xlsx_from<RS: Read + Seek>(
    mut wb: Xlsx<RS>,
    options: &ExcelOptions,
    tx: &SyncSender<Msg>,
) -> Result<(), ExcelError> {
    let names = wb.sheet_names();
    let sheet = pick_sheet(&names, options.sheet.as_ref())?;
    let date1904 = wb.has_1904_epoch();
    if !meta(tx, names, &sheet, date1904) {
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

fn xlsb(path: &Path, options: &ExcelOptions, tx: &SyncSender<Msg>) -> Result<(), ExcelError> {
    let wb: Xlsb<BufReader<File>> = open_workbook(path).map_err(read_err)?;
    xlsb_from(wb, options, tx)
}

fn xlsb_from<RS: Read + Seek>(
    mut wb: Xlsb<RS>,
    options: &ExcelOptions,
    tx: &SyncSender<Msg>,
) -> Result<(), ExcelError> {
    let names = wb.sheet_names();
    let sheet = pick_sheet(&names, options.sheet.as_ref())?;
    let date1904 = wb.has_1904_epoch();
    if !meta(tx, names, &sheet, date1904) {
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

fn send_range(
    tx: &SyncSender<Msg>,
    range: &calamine::Range<Data>,
    date1904: bool,
) -> Result<(), ExcelError> {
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

fn xls(path: &Path, options: &ExcelOptions, tx: &SyncSender<Msg>) -> Result<(), ExcelError> {
    let mut opts = XlsOptions::default();
    opts.force_codepage = options.xls_codepage;
    let file = BufReader::new(File::open(path)?);
    let mut wb = Xls::new_with_options(file, opts).map_err(read_err)?;
    let names = wb.sheet_names();
    let sheet = pick_sheet(&names, options.sheet.as_ref())?;
    let date1904 = wb.has_1904_epoch();
    if !meta(tx, names, &sheet, date1904) {
        return Ok(());
    }
    let range = wb.worksheet_range(&sheet).map_err(read_err)?;
    let index = names_index(&wb.sheet_names(), &sheet);
    let Some(fmts) = xlsfmt::read(path, &sheet, index, options.xls_codepage) else {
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

fn ods(path: &Path, options: &ExcelOptions, tx: &SyncSender<Msg>) -> Result<(), ExcelError> {
    let mut wb: Ods<BufReader<File>> = open_workbook(path).map_err(read_err)?;
    let names = wb.sheet_names();
    let sheet = pick_sheet(&names, options.sheet.as_ref())?;
    if !meta(tx, names, &sheet, false) {
        return Ok(());
    }
    let range = wb.worksheet_range(&sheet).map_err(read_err)?;
    send_range(tx, &range, false)
}

fn html_file(path: &Path, options: &ExcelOptions, tx: &SyncSender<Msg>) -> Result<(), ExcelError> {
    let bytes = fs::read(path)?;
    let (text, _) = html::decode_html(&bytes, options.lang);
    let names = vec!["table".to_string()];
    let sheet = pick_sheet(&names, options.sheet.as_ref())?;
    if !meta(tx, names, &sheet, false) {
        return Ok(());
    }
    for (i, row) in html::main_table(&text).into_iter().enumerate() {
        if tx.send(Msg::Row(i as u32, row)).is_err() {
            break;
        }
    }
    Ok(())
}

fn ssml_file(path: &Path, options: &ExcelOptions, tx: &SyncSender<Msg>) -> Result<(), ExcelError> {
    let bytes = fs::read(path)?;
    let text = decode_xml(&bytes);
    let sheets = ssml::parse(&text).map_err(ExcelError::Read)?;
    let names: Vec<String> = sheets.iter().map(|s| s.name.clone()).collect();
    let sheet = pick_sheet(&names, options.sheet.as_ref())?;
    if !meta(tx, names, &sheet, false) {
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

fn text_file(path: &Path, options: &ExcelOptions, tx: &SyncSender<Msg>) -> Result<(), ExcelError> {
    let csv_options = CsvOptions {
        lang: options.lang,
        header: HeaderMode::No,
        null_values: vec![String::new()],
        ..CsvOptions::default()
    };
    let reader = CsvReader::open(path, csv_options)?;
    let names = vec!["text".to_string()];
    let sheet = pick_sheet(&names, options.sheet.as_ref())?;
    if !meta(tx, names, &sheet, false) {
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
    use super::*;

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
