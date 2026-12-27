use super::*;

fn fixture(name: &str) -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/excel")
        .join(name)
}

#[test]
fn query_options() {
    let q = ExcelQuery {
        sheet: Some("11月".into()),
        header: Some("4".into()),
        header_rows: Some("2".into()),
        range: Some("b4:e".into()),
        lang: Some("ja".into()),
        ..Default::default()
    };
    let o = options_from_query(&q).unwrap();
    assert_eq!(o.sheet, Some(SheetRef::Name("11月".into())));
    assert_eq!(o.header, HeaderRow::Row(4));
    assert_eq!(o.header_rows, 2);
    assert_eq!(o.range.unwrap().to_string(), "B4:E");
    assert_eq!(o.lang, Some(LangHint::Ja));

    let auto = ExcelQuery {
        header: Some("auto".into()),
        range: Some(" ".into()),
        ..Default::default()
    };
    let o = options_from_query(&auto).unwrap();
    assert_eq!(o.header, HeaderRow::Auto);
    assert_eq!(o.range, None);

    let bad = ExcelQuery {
        range: Some("F3:B1".into()),
        ..Default::default()
    };
    assert_eq!(
        options_from_query(&bad).unwrap_err().code,
        "excel_bad_range"
    );
    let bad = ExcelQuery {
        header: Some("x".into()),
        ..Default::default()
    };
    assert_eq!(
        options_from_query(&bad).unwrap_err().code,
        "excel_bad_header"
    );
}

#[test]
fn preview_report_layout() {
    let p = preview_excel(
        &fixture("report_layout.xlsx"),
        ExcelOptions::default(),
        "report_layout.xlsx",
    )
    .unwrap();
    assert_eq!(p.inspection.header_row, Some(4));
    assert_eq!(p.headers[0], "伝票番号");
    assert_eq!(p.sample[0].line, 5);
    assert_eq!(p.sample[0].fields[0], "0001");
    // The grid starts at the title row, above the header.
    assert!(p.grid.rows[0].row < 4);
    assert_eq!(p.grid.columns[0], "A");
    let header = p.grid.rows.iter().find(|r| r.row == 4).unwrap();
    assert_eq!(header.cells[0], "伝票番号");
    assert!(header.kinds.starts_with('t'));
    let first = p.grid.rows.iter().find(|r| r.row == 5).unwrap();
    assert_eq!(&first.kinds[1..2], "d");

    let ranged = preview_excel(
        &fixture("report_layout.xlsx"),
        ExcelOptions {
            range: Some("B4:C".parse().unwrap()),
            ..ExcelOptions::default()
        },
        "report_layout.xlsx",
    )
    .unwrap();
    assert_eq!(ranged.headers, ["日付", "得意先名"]);
    assert_eq!(ranged.range.as_deref(), Some("B4:C"));
    // The grid still shows the whole sheet.
    assert_eq!(ranged.grid.columns.len(), p.grid.columns.len());
}

#[test]
fn missing_sheet_has_a_code() {
    let e = preview_excel(
        &fixture("ja_basic.xlsx"),
        ExcelOptions {
            sheet: Some(SheetRef::Name("無い".into())),
            ..ExcelOptions::default()
        },
        "ja_basic.xlsx",
    )
    .unwrap_err();
    assert_eq!(e.code, "excel_sheet_not_found");
    assert_eq!(e.params["sheets"], "売上明細");
}

#[test]
fn encrypted_workbook_has_a_code() {
    let e = preview_excel(
        &fixture("encrypted_agile.xlsx"),
        ExcelOptions::default(),
        "encrypted_agile.xlsx",
    )
    .unwrap_err();
    assert_eq!(e.code, "excel_encrypted");
}

#[test]
fn disguised_file_issue() {
    let p = preview_excel(
        &fixture("fake_html.xls"),
        ExcelOptions::default(),
        "fake_html.xls",
    )
    .unwrap();
    let i = p
        .issues
        .iter()
        .find(|i| i.code == "excel_disguised")
        .unwrap();
    assert_eq!(i.params["format"], "html");
    assert_eq!(i.params["ext"], "xls");
}

#[test]
fn excel_profile_sampling_can_read_beyond_the_requested_sample() {
    let config = crate::data_api::ProfileQuery {
        profile_sampling: Some("reservoir".into()),
        profile_size: Some("2".into()),
        profile_seed: Some("42".into()),
    }
    .settings()
    .unwrap();
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/excel/report_layout.xlsx");
    let a = preview_excel_profile(&path, ExcelOptions::default(), "layout.xlsx", &config).unwrap();
    let b = preview_excel_profile(&path, ExcelOptions::default(), "layout.xlsx", &config).unwrap();
    assert_eq!(
        serde_json::to_value(&a.profile).unwrap(),
        serde_json::to_value(&b.profile).unwrap()
    );
    assert_eq!(a.profile.sampled_rows, 2);
    assert_eq!(a.profile.rows_seen, a.inspection.rows);
    assert!(!a.profile.complete);
    assert!(a.sample.len() > 2);
}
