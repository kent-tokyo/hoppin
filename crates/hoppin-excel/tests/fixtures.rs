//! Reads every file in `fixtures/excel/` and checks what Hoppin gets out of it.

use std::path::PathBuf;

use hoppin_core::date::Date;
use hoppin_excel::{
    Cell, ExcelError, ExcelOptions, ExcelReader, FileFormat, HeaderRow, MergedCells, Password, Row,
    SheetRef, inspect,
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

fn texts(r: &Row) -> Vec<String> {
    r.cells.iter().map(Cell::to_text).collect()
}

#[test]
fn merged_cells_hidden_rows_and_two_row_header() {
    let opts = ExcelOptions {
        header_rows: 2,
        merged: MergedCells::Fill,
        skip_hidden: true,
        ..ExcelOptions::default()
    };
    for name in ["merged_layout.xlsx", "merged_layout.xls"] {
        let r = ExcelReader::open(fixture(name), opts.clone()).unwrap();
        assert_eq!(r.info().header_row, Some(3), "{name}");
        assert_eq!(
            r.headers(),
            ["地域", "支店", "売上_数量", "売上_金額", "予算"],
            "{name}"
        );
        let got = rows(r);
        // Row 7 (千葉) is hidden; column F (内部メモ) is hidden.
        assert_eq!(
            got.iter().map(|r| r.row).collect::<Vec<_>>(),
            [5, 6, 8, 9, 10],
            "{name}"
        );
        assert_eq!(
            texts(&got[1]),
            ["関東", "横浜", "5", "500", "600"],
            "{name}"
        );
        assert_eq!(texts(&got[3])[0], "関西", "{name}");
        // Formulas come with the values they were saved with.
        assert_eq!(texts(&got[4]), ["合計", "", "28", "2800"], "{name}");
    }

    // Without the options: the merged heading spreads over its columns from
    // the left, hidden rows and columns stay.
    let plain = ExcelOptions {
        header_rows: 2,
        ..ExcelOptions::default()
    };
    let r = ExcelReader::open(fixture("merged_layout.xlsx"), plain).unwrap();
    assert_eq!(
        r.headers(),
        ["地域", "支店", "売上_数量", "売上_金額", "予算", "内部メモ"]
    );
    let got = rows(r);
    assert_eq!(got.len(), 6);
    assert_eq!(texts(&got[1])[0], "");

    // A data start row skips the rows above it.
    let from8 = ExcelOptions {
        header_rows: 2,
        data_start: Some(8),
        ..ExcelOptions::default()
    };
    let r = ExcelReader::open(fixture("merged_layout.xls"), from8).unwrap();
    assert_eq!(rows(r).first().map(|r| r.row), Some(8));
}

#[test]
fn layout_in_inspect() {
    let report = inspect(&fixture("merged_layout.xlsx"), ExcelOptions::default()).unwrap();
    let l = report.layout.unwrap();
    assert_eq!(
        (l.merged_ranges, l.hidden_rows, l.hidden_columns),
        (8, 1, 1)
    );
    assert_eq!(l.formulas_without_value, 0);
    // openpyxl writes formulas without values.
    let report = inspect(&fixture("report_layout.xlsx"), ExcelOptions::default()).unwrap();
    assert_eq!(report.layout.as_ref().unwrap().formulas_without_value, 1);
    assert!(report.to_text().contains("no saved value"));
}

#[test]
fn layout_options_on_formats_without_layout() {
    let opts = ExcelOptions {
        merged: MergedCells::Fill,
        ..ExcelOptions::default()
    };
    for name in ["ja_basic.ods", "poi_testVarious.xlsb"] {
        let e = ExcelReader::open(fixture(name), opts.clone()).err();
        assert!(
            matches!(e, Some(ExcelError::OptionUnsupported(_))),
            "{name}: {e:?}"
        );
    }
}

#[test]
fn memory_limit_for_formats_read_whole() {
    let opts = ExcelOptions {
        max_memory: Some(1024),
        ..ExcelOptions::default()
    };
    for name in ["ja_basic.xls", "ja_basic.ods"] {
        let e = ExcelReader::open(fixture(name), opts.clone()).err();
        assert!(
            matches!(e, Some(ExcelError::TooLarge { .. })),
            "{name}: {e:?}"
        );
    }
    // Streamed formats are not limited.
    assert!(ExcelReader::open(fixture("ja_basic.xlsx"), opts).is_ok());
}

#[test]
fn several_sheets_as_one_source() {
    use hoppin_core::data::{Item, RecordSource, Value};
    use hoppin_excel::{ExcelSource, SheetSelection};

    let months = "2026-10,空,2026-11".parse::<SheetSelection>().unwrap();
    let mut src = ExcelSource::open_sheets(
        fixture("monthly_sheets.xlsx"),
        ExcelOptions::default(),
        &months,
        Some("月".into()),
    )
    .unwrap();
    assert_eq!(
        src.schema().names().collect::<Vec<_>>(),
        ["月", "日付", "商品", "金額"]
    );
    let mut got = Vec::new();
    while let Some(item) = src.next_item().unwrap() {
        let Item::Row(r) = item else {
            panic!("{item:?}")
        };
        got.push((r.values[0].clone(), r.values[2].clone()));
    }
    assert_eq!(
        got,
        [
            (Value::Text("2026-10".into()), Value::Text("りんご".into())),
            (Value::Text("2026-10".into()), Value::Text("みかん".into())),
            (Value::Text("2026-11".into()), Value::Text("ぶどう".into())),
        ]
    );

    // In the order given, by name or position.
    let list = "2026-11, 1".parse::<SheetSelection>().unwrap();
    let src = ExcelSource::open_sheets(
        fixture("monthly_sheets.xlsx"),
        ExcelOptions::default(),
        &list,
        None,
    )
    .unwrap();
    assert_eq!(src.sheets(), ["2026-11", "2026-10"]);

    // Every sheet: 集計 has other columns, which is an error once reached.
    let opened = ExcelSource::open_sheets(
        fixture("monthly_sheets.xlsx"),
        ExcelOptions::default(),
        &SheetSelection::All,
        None,
    );
    // Small sheets are all read while sampling the column types.
    let err = match opened {
        Err(e) => e.to_string(),
        Ok(mut src) => loop {
            match src.next_item() {
                Ok(Some(_)) => {}
                Ok(None) => panic!("no error"),
                Err(e) => break e.to_string(),
            }
        },
    };
    assert!(err.contains("集計"), "{err}");
}

#[test]
fn password_protected_xls() {
    let with = |pw: &str| ExcelOptions {
        password: Some(Password(pw.into())),
        ..ExcelOptions::default()
    };
    // RC4 (LibreOffice), Japanese content: the same rows as ja_basic.xls.
    let r = ExcelReader::open(fixture("encrypted_rc4.xls"), with("hoppin")).unwrap();
    assert!(r.was_encrypted());
    assert_eq!(r.headers(), SALES_HEADERS);
    let plain = rows(open("ja_basic.xls"));
    assert_eq!(rows(r), plain);
    let e = ExcelReader::open(fixture("encrypted_rc4.xls"), with("nope")).err();
    assert!(matches!(e, Some(ExcelError::WrongPassword)), "{e:?}");
    let e = ExcelReader::open(fixture("encrypted_rc4.xls"), ExcelOptions::default()).err();
    assert!(matches!(e, Some(ExcelError::Encrypted)), "{e:?}");

    // RC4 CryptoAPI (POI 35897-type4.xls) and RC4 with Cyrillic sheet names.
    let r = ExcelReader::open(fixture("poi_35897-type4.xls"), with("freedom")).unwrap();
    assert_eq!(r.headers(), ["column_1"]);
    assert_eq!(rows(r)[0].cells, [text("hello there!")]);
    let r = ExcelReader::open(fixture("poi_password.xls"), with("password")).unwrap();
    assert_eq!(r.info().sheets, ["Лист1", "Лист2", "Лист3"]);

    // XOR obfuscation is not supported, and says so.
    let e = ExcelReader::open(fixture("poi_xor-encryption-abc.xls"), with("abc")).err();
    assert!(matches!(e, Some(ExcelError::Unsupported(_))), "{e:?}");
}

#[test]
fn xlsx_output_round_trip() {
    use hoppin_core::data::{DataType, Field, Item, Row as DataRow, Schema, Value};
    use hoppin_engine::Pipeline;
    use hoppin_engine::memory::MemorySource;
    use hoppin_engine::transform::AddConstant;
    use hoppin_excel::{XlsxOptions, XlsxSink};
    use std::io::Read;

    let schema = Schema::new(vec![
        Field::new("伝票番号", DataType::String),
        Field::new("日付", DataType::Date),
        Field::new(
            "金額",
            DataType::Decimal {
                precision: 20,
                scale: 2,
            },
        ),
        Field::new("数量", DataType::Integer),
    ]);
    let row = |n: u64, id: &str, amount: &str, qty: Option<i64>| {
        Item::Row(DataRow {
            row: n,
            values: vec![
                Value::Text(id.into()),
                Value::Date(Date::new(2026, 11, n as u8).unwrap()),
                Value::decimal(amount).unwrap(),
                qty.map_or(Value::Null, Value::Int),
            ],
        })
    };
    let items = vec![
        row(1, "0001", "1650.50", Some(3)),
        row(2, "髙橋①", "123456789012345678.90", None),
    ];
    let dir = std::env::temp_dir().join(format!("hoppin-xlsx-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("出力.xlsx");
    let options = XlsxOptions {
        sheet_name: Some("2026/11 売上".into()),
        lang: Some(hoppin_encoding::LangHint::Ja),
    };
    let mut sink = XlsxSink::create_with(&path, options).unwrap();
    let report = Pipeline::new(MemorySource::new("mem", schema, items))
        .transform(AddConstant::new("年月", Value::Text("202611".into())))
        .run(&mut sink)
        .unwrap();
    assert_eq!((report.written, report.rejected), (2, 0));

    let r = ExcelReader::open(&path, ExcelOptions::default()).unwrap();
    assert_eq!(r.info().sheets, ["2026_11 売上"]);
    assert_eq!(r.headers(), ["伝票番号", "日付", "金額", "数量", "年月"]);
    let got = rows(r);
    assert_eq!(got[0].cells[0], text("0001"));
    assert_eq!(got[0].cells[1], date(2026, 11, 1));
    assert_eq!(got[1].cells[1], date(2026, 11, 2));
    assert_eq!(got[0].cells[2], Cell::Float(1650.5));
    assert_eq!(got[0].cells[3], Cell::Float(3.0));
    // Too many digits for a double: kept exactly, as text.
    assert_eq!(got[1].cells[2], text("123456789012345678.90"));
    assert_eq!(got[1].cells[0], text("髙橋①"));
    assert!(got[1].cells[3].is_null());

    // Japanese font, bold frozen header with a filter, columns sized to the names.
    let mut zip = zip::ZipArchive::new(std::fs::File::open(&path).unwrap()).unwrap();
    let mut part = |name: &str| {
        let mut s = String::new();
        zip.by_name(name).unwrap().read_to_string(&mut s).unwrap();
        s
    };
    assert!(part("xl/styles.xml").contains("Yu Gothic"));
    let sheet = part("xl/worksheets/sheet1.xml");
    assert!(sheet.contains("state=\"frozen\""), "{sheet}");
    assert!(sheet.contains("<cols>"), "{sheet}");
    assert!(part("xl/workbook.xml").contains("_xlnm._FilterDatabase"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn xlsb_from_excel_2007_beta() {
    // Sheet records with an extra field (Excel 2007 Beta 2): Calamine stops
    // with "Unrecognized sheet relationship id"; Hoppin repairs a copy.
    let r = ExcelReader::open(
        fixture("poi_Simple.xlsb"),
        ExcelOptions {
            header: HeaderRow::None,
            ..ExcelOptions::default()
        },
    )
    .unwrap();
    assert_eq!(r.info().sheets, ["Sheet1", "Sheet2", "Sheet3"]);
    assert_eq!(
        rows(r)[0].cells,
        [text(
            "This is an example spreadsheet created with Microsoft Excel 2007 Beta 2."
        )]
    );
}

#[test]
fn cell_range() {
    let opts = |range: &str| ExcelOptions {
        range: Some(range.parse().unwrap()),
        ..ExcelOptions::default()
    };
    // The header is found inside the range; columns left and right of it
    // and rows below it are left out.
    let r = ExcelReader::open(fixture("report_layout.xlsx"), opts("B4:D6")).unwrap();
    assert_eq!(r.info().header_row, Some(4));
    assert_eq!(r.headers(), ["日付", "得意先名", "数量"]);
    let got = rows(r);
    assert_eq!(got.iter().map(|r| r.row).collect::<Vec<_>>(), [5, 6]);
    assert_eq!(got[0].cells[0], date(2026, 11, 1));

    // Open end: to the last row.
    let no_header = ExcelOptions {
        header: HeaderRow::None,
        ..opts("A5:A")
    };
    let r = ExcelReader::open(fixture("report_layout.xlsx"), no_header).unwrap();
    assert_eq!(r.info().header_row, None);
    let got = rows(r);
    assert_eq!(got[0].cells, [text("0001")]);
    assert!(got.iter().all(|r| r.cells.len() == 1));

    // Hidden columns inside the range are still left out.
    let r = ExcelReader::open(
        fixture("merged_layout.xlsx"),
        ExcelOptions {
            header_rows: 2,
            skip_hidden: true,
            merged: MergedCells::Fill,
            ..opts("C3:F10")
        },
    )
    .unwrap();
    assert_eq!(r.headers(), ["売上_数量", "売上_金額", "予算"]);
    assert_eq!(texts(&rows(r)[1]), ["5", "500", "600"]);
}
