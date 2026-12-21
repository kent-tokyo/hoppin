//! Hop Excel Input's zero-based sheet offsets.
use crate::{HopFile, Project, import};
use hoppin_core::data::Value;
use hoppin_engine::runner::{self, Capture, RunOptions};
use std::sync::Arc;

fn xml(header: &str, row: &str, col: &str) -> String {
    format!(
        r#"<pipeline><info><name>report</name></info><order><hop><from>input</from><to>output</to><enabled>Y</enabled></hop></order>
    <transform><name>input</name><type>ExcelInput</type><header>{header}</header><file><name>report.xlsx</name></file><sheets><sheet><name>11月</name><startrow>{row}</startrow><startcol>{col}</startcol></sheet></sheets></transform>
    <transform><name>output</name><type>TextFileOutput</type><separator>,</separator><header>Y</header><file><name>out</name><extention>csv</extention></file></transform></pipeline>"#
    )
}

#[test]
fn excel_offsets_skip_titles_and_leading_columns_with_and_without_header() {
    let dir = std::env::temp_dir().join(format!("hoppin-excel-start-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let fixture = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/excel/report_layout.xlsx");
    std::fs::copy(fixture, dir.join("report.xlsx")).unwrap();
    for (header, row, col, range, company) in [
        ("Y", "3", "1", "B4:", 1),
        ("N", "4", "1", "B5:", 1),
        ("Y", "3", "0", "A4:", 2),
        ("N", "4", "0", "A5:", 2),
    ] {
        let file = HopFile::parse(xml(header, row, col).as_bytes()).unwrap();
        let converted = import::convert(&file, &Project::find(&dir), &dir, &[]).unwrap();
        let toml = converted.definition.to_toml();
        assert!(toml.contains(&format!("range = \"{range}\"")), "{toml}");
        assert!(
            !converted
                .notes
                .iter()
                .any(|note| note.contains("start column is not applied"))
        );
        let definition = hoppin_engine::definition::parse(&toml).unwrap();
        let capture = Arc::new(Capture::new("output"));
        runner::run(
            &definition,
            &RunOptions {
                base_dir: dir.clone(),
                capture: Some(capture.clone()),
                ..Default::default()
            },
        )
        .unwrap();
        let schema = capture.schema.lock().unwrap().clone().unwrap();
        let rows = capture.rows.lock().unwrap();
        assert_eq!(rows.len(), 4);
        assert_eq!(schema.fields.len(), company + 3);
        if header == "Y" {
            assert_eq!(schema.fields[company - 1].name, "日付");
            assert_eq!(schema.fields[company].name, "得意先名");
        }
        assert_eq!(rows[0][company], Value::Text("株式会社サンプル".into()));
        assert_eq!(rows[2][company], Value::Text("（株）テスト".into()));
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn hop_excel_modes_use_distinct_xlsx_readers_and_keep_values() {
    let dir = std::env::temp_dir().join(format!("hoppin-excel-modes-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let fixture = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/excel/report_layout.xlsx");
    std::fs::copy(fixture, dir.join("report.xlsx")).unwrap();
    let mut outputs = Vec::new();
    for (mode, expected_calamine) in [("SAX_POI", false), ("POI", true)] {
        let source = xml("Y", "3", "1").replace(
            "<type>ExcelInput</type>",
            &format!("<type>ExcelInput</type><spreadsheet_type>{mode}</spreadsheet_type>"),
        );
        let file = HopFile::parse(source.as_bytes()).unwrap();
        let imported = import::convert(&file, &Project::find(&dir), &dir, &[]).unwrap();
        let toml = imported.definition.to_toml();
        assert_eq!(
            toml.contains("xlsx-reader = \"calamine\""),
            expected_calamine
        );
        let definition = hoppin_engine::definition::parse(&toml).unwrap();
        let capture = Arc::new(Capture::new("output"));
        runner::run(
            &definition,
            &RunOptions {
                base_dir: dir.clone(),
                capture: Some(capture.clone()),
                ..Default::default()
            },
        )
        .unwrap();
        outputs.push(capture.rows.lock().unwrap().clone());
    }
    assert_eq!(outputs[0], outputs[1]);
    assert_eq!(outputs[0].len(), 4);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn excel_invalid_offsets_are_not_silently_defaulted() {
    let dir = std::env::temp_dir();
    for (row, col, expected) in [
        ("-1", "0", "startrow"),
        ("0", "16384", "startcol"),
        ("4294967295", "0", "startrow"),
        ("0", "x", "startcol"),
    ] {
        let file = HopFile::parse(xml("Y", row, col).as_bytes()).unwrap();
        let error = import::convert(&file, &Project::find(&dir), &dir, &[]).unwrap_err();
        assert!(error.contains(expected), "{error}");
    }
    assert_eq!(super::excel_column_name(0), "A");
    assert_eq!(super::excel_column_name(26), "AA");
    assert_eq!(super::excel_column_name(16_383), "XFD");
}

#[test]
#[ignore = "requires HOPPIN_HOP_TRANSFORMS pointing to a writable copy of the pinned Hop transforms project"]
fn official_excel_basic_golden() {
    let project = std::path::PathBuf::from(std::env::var_os("HOPPIN_HOP_TRANSFORMS").unwrap());
    let source = project.join("0053-excel-input-xlsx-basic.hpl");
    let test_path = project.join("metadata/unit-test/0053-excel-input-xlsx-basic UNIT.json");
    let imported_test = crate::import_test::import_test(&test_path).unwrap();
    let imported = import::import(&source, &[]).unwrap();
    std::fs::write(
        crate::import_wf::imported_name(&source.to_string_lossy()),
        imported.definition.to_toml(),
    )
    .unwrap();
    let params = vec![(
        "PROJECT_HOME".into(),
        project.to_string_lossy().into_owned(),
    )];
    let failures =
        hoppin_engine::unit_test::run(&imported_test.test, &test_path, &params, &[]).unwrap();
    assert!(failures.is_empty(), "{failures:#?}");
}
