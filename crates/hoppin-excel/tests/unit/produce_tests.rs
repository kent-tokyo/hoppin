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
