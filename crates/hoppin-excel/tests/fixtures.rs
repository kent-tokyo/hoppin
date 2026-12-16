//! Reads every file in `fixtures/excel/` and checks what Hoppin gets out of it.

use std::path::PathBuf;

use hoppin_core::date::Date;
use hoppin_excel::{
    Cell, ExcelError, ExcelOptions, ExcelReader, FileFormat, HeaderRow, Password, Row, SheetRef,
    inspect,
};

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/excel")
        .join(name)
}

fn open(name: &str) -> ExcelReader {
    ExcelReader::open(fixture(name), ExcelOptions::default())
        .unwrap_or_else(|e| panic!("{name}: {e}"))
}

fn rows(r: ExcelReader) -> Vec<Row> {
    r.collect::<Result<_, _>>().unwrap()
}

fn date(y: u16, m: u8, d: u8) -> Cell {
    Cell::Date(Date::new(y, m, d).unwrap())
}

fn text(s: &str) -> Cell {
    Cell::Text(s.into())
}

const SALES_HEADERS: [&str; 7] = [
    "日付",
    "得意先",
    "商品名",
    "数量",
    "金額",
    "column_6",
    "和暦",
];

/// The same sales sheet saved by different tools and in different formats.
#[test]
fn sales_sheet_in_every_container() {
    for (name, format) in [
        ("ja_basic.xlsx", FileFormat::Xlsx),
        ("ja_basic.xls", FileFormat::Xls),
        ("ja_basic.ods", FileFormat::Ods),
        ("strict.xlsx", FileFormat::Xlsx),
        ("phonetic.xlsx", FileFormat::Xlsx),
        ("date1904.xlsx", FileFormat::Xlsx),
        ("tool_quirks_abs_paths.xlsx", FileFormat::Xlsx),
        ("tool_quirks_part_case.xlsx", FileFormat::Xlsx),
    ] {
        let r = open(name);
        assert_eq!(r.info().format, format, "{name}");
        assert_eq!(r.info().sheet, "売上明細", "{name}");
        assert_eq!(r.info().header_row, Some(1), "{name}");
        assert_eq!(r.headers(), SALES_HEADERS, "{name}");
        assert_eq!(r.info().date1904, name == "date1904.xlsx", "{name}");
        let rows = rows(r);
        let second = &rows[1];
        assert_eq!(second.row, 3, "{name}");
        assert_eq!(second.cells[1], text("株式会社テスト2"), "{name}");
        // Characters outside JIS X 0208 survive.
        assert_eq!(second.cells[2], text("髙橋の﨑ラーメン①"), "{name}");
        // G3 has an era format (平成/令和): read as a date, not 43586.
        assert_eq!(second.cells[6], date(2019, 5, 1), "{name}");
        // The first column is a date with a time format.
        match &second.cells[0] {
            Cell::Date(d) => assert_eq!(*d, Date::new(2026, 11, 2).unwrap(), "{name}"),
            Cell::Timestamp(t) => assert_eq!(t.date, Date::new(2026, 11, 2).unwrap(), "{name}"),
            other => panic!("{name}: {other:?}"),
        }
    }
}

#[test]
fn file_without_cell_references() {
    let r = open("tool_quirks_no_refs.xlsx");
    assert_eq!(
        r.headers(),
        ["日付", "得意先", "商品名", "数量", "金額", "和暦"]
    );
    let rows = rows(r);
    assert_eq!(rows[1].cells[5], date(2019, 5, 1));
}

#[test]
fn every_cjk_date_format_is_a_date() {
    let r = open("cjk_dates.xlsx");
    assert_eq!(r.headers(), ["format", "value"]);
    let rows = rows(r);
    assert_eq!(rows.len(), 9);
    for row in rows {
        if row.cells[0] == text("h:mm") {
            // Times of day without a date come out as text.
            assert_eq!(row.cells[1], text("09:30:00"));
            continue;
        }
        assert!(
            matches!(row.cells[1], Cell::Date(_) | Cell::Timestamp(_)),
            "{:?} gave {:?}",
            row.cells[0],
            row.cells[1]
        );
    }
}

#[test]
fn header_below_title_rows() {
    let r = open("report_layout.xlsx");
    assert_eq!(r.info().header_row, Some(4));
    assert_eq!(
        r.headers(),
        ["伝票番号", "日付", "得意先名", "数量", "金額（税込）"]
    );
    let rows = rows(r);
    // Leading zeros of a text column are kept.
    assert_eq!(rows[0].cells[0], text("0001"));
    assert_eq!(rows[0].cells[1], date(2026, 11, 1));
}

#[test]
fn header_row_and_sheet_options() {
    let options = ExcelOptions {
        sheet: Some(SheetRef::Name("11月".into())),
        header: HeaderRow::Row(4),
        ..ExcelOptions::default()
    };
    let r = ExcelReader::open(fixture("report_layout.xlsx"), options).unwrap();
    assert_eq!(r.headers()[0], "伝票番号");

    let options = ExcelOptions {
        header: HeaderRow::None,
        ..ExcelOptions::default()
    };
    let r = ExcelReader::open(fixture("ja_basic.xlsx"), options).unwrap();
    assert_eq!(r.headers()[0], "column_1");
    assert_eq!(rows(r)[0].cells[0], text("日付"));

    let options = ExcelOptions {
        sheet: Some(SheetRef::Name("無い".into())),
        ..ExcelOptions::default()
    };
    match ExcelReader::open(fixture("ja_basic.xlsx"), options) {
        Err(ExcelError::SheetNotFound { available, .. }) => assert_eq!(available, ["売上明細"]),
        other => panic!("{:?}", other.map(|r| r.info().clone())),
    }
}

/// `.xls` files that are really something else.
#[test]
fn disguised_xls_files() {
    for (name, format) in [
        ("fake_html.xls", FileFormat::Html),
        ("fake_spreadsheetml.xls", FileFormat::SpreadsheetMl2003),
        ("fake_csv_sjis.xls", FileFormat::Text),
    ] {
        let r = open(name);
        assert_eq!(r.info().format, format, "{name}");
        assert_eq!(r.info().disguised_as.as_deref(), Some("xls"), "{name}");
        assert_eq!(r.headers(), ["日付", "金額"], "{name}");
        let first = rows(r)[0].cells[0].clone();
        // SpreadsheetML has typed cells; HTML and CSV are text until inferred.
        assert!(
            first == text("2026/11/01") || first == date(2026, 11, 1),
            "{name}: {first:?}"
        );
    }
}

/// Excel 95 (BIFF5): Calamine 0.40 reads its plain numbers as dates.
#[test]
fn excel_95_numbers_stay_numbers() {
    let r = open("poi_testEXCEL_95.xls");
    assert_eq!(r.info().format, FileFormat::Xls);
    assert_eq!(r.info().header_row, Some(4));
    assert_eq!(r.headers()[1..3], ["Number", "Square"]);
    let rows = rows(r);
    assert_eq!(rows[1].cells[1], Cell::Float(2.0));
    assert_eq!(rows[1].cells[2], Cell::Float(4.0));
}

#[test]
fn xlsb_and_strict_from_poi() {
    let r = open("poi_testVarious.xlsb");
    assert_eq!(r.info().format, FileFormat::Xlsb);
    assert_eq!(rows(r)[0].cells[1], text("This is a string"));

    let r = open("poi_sample.strict.xlsx");
    assert_eq!(rows(r)[0].cells, [text("Lorem"), Cell::Float(111.0)]);

    let r = open("poi_51519.xlsx");
    assert_eq!(rows(r)[0].cells[1], text("豊田"));
}

/// A tiny file that expands to megabytes of empty cells (POI refuses it).
#[test]
fn high_compression_ratio() {
    let r = open("high_ratio.xlsx");
    let rows = rows(r);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].cells, [text("日付")]);
}

#[test]
fn clear_errors() {
    let err = |name: &str| ExcelReader::open(fixture(name), ExcelOptions::default()).err();
    assert!(matches!(
        err("encrypted_agile.xlsx"),
        Some(ExcelError::Encrypted)
    ));
    assert!(matches!(
        err("poi_testEXCEL_4.xls"),
        Some(ExcelError::Unsupported(_))
    ));
}

#[test]
fn cell_limit() {
    let options = ExcelOptions {
        max_cells: Some(10),
        ..ExcelOptions::default()
    };
    // The header search reads ahead, so the limit can trip in `open`.
    let result = ExcelReader::open(fixture("ja_basic.xlsx"), options)
        .and_then(|r| r.collect::<Result<Vec<Row>, _>>());
    assert!(matches!(result, Err(ExcelError::TooManyCells(10))));
}

#[test]
fn inspect_report() {
    let report = inspect(&fixture("report_layout.xlsx"), ExcelOptions::default()).unwrap();
    assert_eq!(report.header_row, Some(4));
    assert_eq!(report.columns.len(), 5);
    let text = report.to_text();
    assert!(text.contains("伝票番号"), "{text}");
}

#[test]
fn record_source() {
    use hoppin_core::data::{DataType, Item, RecordSource, Value};
    use hoppin_excel::ExcelSource;

    let mut src =
        ExcelSource::open(fixture("report_layout.xlsx"), ExcelOptions::default()).unwrap();
    let types: Vec<DataType> = src.schema().fields.iter().map(|f| f.ty).collect();
    assert_eq!(
        types,
        [
            DataType::String,
            DataType::Date,
            DataType::String,
            DataType::Integer,
            DataType::Decimal {
                precision: 6,
                scale: 1
            },
        ]
    );
    let Some(Item::Row(first)) = src.next_item().unwrap() else {
        panic!("no row");
    };
    assert_eq!(first.row, 5);
    assert_eq!(first.values[0], Value::Text("0001".into()));
    assert_eq!(first.values[4], Value::Decimal("1650".into()));
    let mut rows = 1;
    while let Some(item) = src.next_item().unwrap() {
        assert!(matches!(item, Item::Row(_)), "{item:?}");
        rows += 1;
    }
    assert_eq!(rows, 4);
}

#[test]
fn password_protected_workbook() {
    let with = |pw: &str| ExcelOptions {
        password: Some(Password(pw.into())),
        ..ExcelOptions::default()
    };
    let r = ExcelReader::open(fixture("encrypted_agile.xlsx"), with("hoppin")).unwrap();
    assert!(r.was_encrypted());
    assert_eq!(r.info().format, FileFormat::Xlsx);
    assert_eq!(r.headers(), SALES_HEADERS);
    assert_eq!(rows(r)[1].cells[2], text("髙橋の﨑ラーメン①"));

    let wrong = ExcelReader::open(fixture("encrypted_agile.xlsx"), with("nope")).err();
    assert!(
        matches!(wrong, Some(ExcelError::WrongPassword)),
        "{wrong:?}"
    );
    // A password for a file that isn't encrypted is ignored.
    assert!(ExcelReader::open(fixture("ja_basic.xlsx"), with("x")).is_ok());
}
