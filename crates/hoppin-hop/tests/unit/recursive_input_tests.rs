use crate::{HopFile, Project, import};
use hoppin_core::data::Value;
use hoppin_engine::runner::{self, Capture, RunOptions};
use std::sync::Arc;

#[test]
fn imports_and_executes_csv_input_with_recursive_mask() {
    let dir = std::env::temp_dir().join(format!("hoppin-recursive-csv-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("data/eu/jan")).unwrap();
    std::fs::create_dir_all(dir.join("data/apac/feb")).unwrap();
    for (name, contents) in [
        ("data/root.csv", "entity\nRoot\n"),
        ("data/eu/jan/sales.csv", "entity\nEU\n"),
        ("data/apac/feb/sales.csv", "entity\nAPAC\n"),
        ("data/eu/jan/notes.txt", "ignore\n"),
    ] {
        std::fs::write(dir.join(name), contents).unwrap();
    }
    let xml = r#"<pipeline><info><name>finance</name></info><order><hop><from>input</from><to>output</to><enabled>Y</enabled></hop></order>
    <transform><name>input</name><type>TextFileInput2</type><file_type>CSV</file_type><separator>,</separator><header>Y</header><file><name>data</name><filemask>.*\.csv</filemask><include_subfolders>Y</include_subfolders></file><fields><field><name>entity</name><type>String</type></field></fields></transform>
    <transform><name>output</name><type>TextFileOutput</type><separator>,</separator><header>Y</header><file><name>result</name><extention>csv</extention></file></transform></pipeline>"#;
    let file = HopFile::parse(xml.as_bytes()).unwrap();
    let converted = import::convert(&file, &Project::find(&dir), &dir, &[]).unwrap();
    assert!(converted.notes.iter().any(|n| n.contains("symbolic links")));
    let toml = converted.definition.to_toml();
    assert!(toml.contains("data/**/*.csv"), "{toml}");
    let def = hoppin_engine::definition::parse(&toml).unwrap();
    let capture = Arc::new(Capture::new("output"));
    runner::run(
        &def,
        &RunOptions {
            base_dir: dir.clone(),
            capture: Some(capture.clone()),
            ..Default::default()
        },
    )
    .unwrap();
    let rows = capture.rows.lock().unwrap();
    assert_eq!(
        *rows,
        vec![
            vec![Value::Text("APAC".into())],
            vec![Value::Text("EU".into())],
            vec![Value::Text("Root".into())]
        ]
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn recursive_exclude_masks_are_reported() {
    let xml = r#"<transform><file><name>data</name><filemask>.*\.csv</filemask><include_subfolders>Y</include_subfolders><exclude_filemask>test.*</exclude_filemask></file></transform>"#;
    let e = crate::xml::parse(xml.as_bytes()).unwrap();
    let error = super::input_file(&e).unwrap_err();
    assert!(error.contains("exclude"), "{error}");
}

#[test]
fn imports_and_executes_recursive_excel_input() {
    let dir = std::env::temp_dir().join(format!("hoppin-recursive-excel-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("data/apac")).unwrap();
    std::fs::create_dir_all(dir.join("data/eu/month")).unwrap();
    let fixture = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/excel/ja_basic.xlsx");
    std::fs::copy(&fixture, dir.join("data/apac/report.xlsx")).unwrap();
    std::fs::copy(&fixture, dir.join("data/eu/month/report.xlsx")).unwrap();
    let xml = r#"<pipeline><info><name>excel</name></info><order><hop><from>input</from><to>output</to><enabled>Y</enabled></hop></order>
    <transform><name>input</name><type>ExcelInput</type><header>Y</header><file><name>data</name><filemask>.*\.xlsx</filemask><include_subfolders>Y</include_subfolders></file></transform>
    <transform><name>output</name><type>TextFileOutput</type><separator>,</separator><header>Y</header><file><name>result</name><extention>csv</extention></file></transform></pipeline>"#;
    let file = HopFile::parse(xml.as_bytes()).unwrap();
    let converted = import::convert(&file, &Project::find(&dir), &dir, &[]).unwrap();
    let def = hoppin_engine::definition::parse(&converted.definition.to_toml()).unwrap();
    let capture = Arc::new(Capture::new("output"));
    runner::run(
        &def,
        &RunOptions {
            base_dir: dir.clone(),
            capture: Some(capture.clone()),
            ..Default::default()
        },
    )
    .unwrap();
    let rows = capture.rows.lock().unwrap();
    assert!(!rows.is_empty() && rows.len().is_multiple_of(2));
    let (first, second) = rows.split_at(rows.len() / 2);
    assert_eq!(first, second);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn recursive_input_without_mask_handles_folders_and_named_files() {
    for (name, expected) in [
        ("data", "data/**/*"),
        ("data/report.csv", "data/report.csv/**/*"),
    ] {
        let xml = format!(
            "<transform><file><name>{name}</name><include_subfolders>Y</include_subfolders></file></transform>"
        );
        let e = crate::xml::parse(xml.as_bytes()).unwrap();
        assert_eq!(super::input_file(&e).unwrap(), expected);
    }
    let remote = crate::xml::parse(b"<transform><file><name>sftp://host/data</name><include_subfolders>Y</include_subfolders></file></transform>").unwrap();
    assert!(
        super::input_file(&remote)
            .unwrap_err()
            .contains("local paths only")
    );
}
