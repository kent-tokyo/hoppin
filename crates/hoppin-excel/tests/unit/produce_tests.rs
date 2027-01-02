use std::path::PathBuf;

use calamine::Xlsx;

use super::*;

/// The reference reader: Calamine's cell reader, which read `.xlsx`
/// until elixcee's row reader took over.
fn calamine_xlsx(path: &Path, options: &ExcelOptions, tx: &Tx) -> Result<(), ExcelError> {
    let mut wb: Xlsx<BufReader<File>> = open_workbook(path).map_err(read_err)?;
    let names = wb.sheet_names();
    let sheet = pick_sheet(&names, options.sheet.as_ref())?;
    let date1904 = wb.has_1904_epoch();
    if !meta(tx, names, &sheet, date1904, None) {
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
            let calamine = produce(|tx| calamine_xlsx(&path, &options, tx));
            let rows = produce(|tx| xlsx(&path, &options, tx));
            assert_eq!(rows, calamine, "{name} sheet {sheet}");
            let in_memory = produce(|tx| xlsx_bytes(&bytes, &options, tx));
            assert_eq!(in_memory, calamine, "{name} sheet {sheet} from memory");
            checked += 1;
        }
    }
    assert!(checked >= 40, "{checked}");
}

/// What elixcee's row reader sends for one sheet of the file at `path`,
/// failing the test if it can't open it.
fn rows_only(path: &Path, sheet: &str) -> String {
    let options = ExcelOptions {
        sheet: Some(SheetRef::Name(sheet.into())),
        ..ExcelOptions::default()
    };
    produce(|tx| {
        xlsx_rows(
            || rows::sheet_names(path),
            |name| RowReader::open(path, name, row_reader_options()),
            &options,
            tx,
            &|_| None,
        )
    })
}

/// When the names can't be listed (elixcee refuses to for a worksheet over
/// 256 MiB of XML), the row reader still reads the sheet asked for.
#[test]
fn row_reader_is_used_when_the_names_cannot_be_listed() {
    let path = fixture("monthly_sheets.xlsx");
    for index in 1..=2 {
        let options = ExcelOptions {
            sheet: Some(SheetRef::Index(index)),
            ..ExcelOptions::default()
        };
        let got = produce(|tx| {
            xlsx_rows(
                || Err("ZIP entry is too large".into()),
                |name| RowReader::open(&path, name, row_reader_options()),
                &options,
                tx,
                &|_| None,
            )
        });
        let calamine = produce(|tx| calamine_xlsx(&path, &options, tx));
        assert_eq!(got, calamine, "sheet {index}");
    }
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
        let calamine = produce(|tx| calamine_xlsx(&path, &options, tx));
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
