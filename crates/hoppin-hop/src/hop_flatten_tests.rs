use crate::{HopFile, Project, import};
use hoppin_core::data::Value;
use hoppin_engine::runner::{self, Capture, RunOptions};
use std::sync::Arc;

#[test]
fn imported_flattener_preserves_order_and_partial_group() {
    let dir = std::env::temp_dir().join(format!("hoppin-flatten-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let xml = r#"<pipeline><info><name>flatten</name></info>
    <order><hop><from>input</from><to>flatten</to><enabled>Y</enabled></hop><hop><from>flatten</from><to>output</to><enabled>Y</enabled></hop></order>
    <transform><name>input</name><type>DataGrid</type><fields><field><name>entity</name><type>String</type></field><field><name>amount</name><type>Integer</type></field></fields><data><line><item>A</item><item>10</item></line><line><item>B</item><item>20</item></line><line><item>C</item><item>30</item></line></data></transform>
    <transform><name>flatten</name><type>Flattener</type><field_name>amount</field_name><fields><field><name>first</name></field><field><name>second</name></field></fields></transform>
    <transform><name>output</name><type>TextFileOutput</type><separator>,</separator><header>Y</header><file><name>result</name><extention>csv</extention></file></transform></pipeline>"#;
    let file = HopFile::parse(xml.as_bytes()).unwrap();
    let result = import::convert(&file, &Project::find(&dir), &dir, &[]).unwrap();
    let definition = hoppin_engine::definition::parse(&result.definition.to_toml()).unwrap();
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
    assert_eq!(
        schema.names().collect::<Vec<_>>(),
        ["entity", "first", "second"]
    );
    let rows = capture.rows.lock().unwrap();
    assert_eq!(
        rows.as_slice(),
        &[
            vec![Value::Text("B".into()), Value::Int(10), Value::Int(20)],
            vec![Value::Text("C".into()), Value::Int(30), Value::Null]
        ]
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
#[ignore = "requires HOPPIN_HOP_TRANSFORMS pointing to a writable copy of the pinned Hop transforms project"]
fn official_flattener_golden() {
    let project = std::path::PathBuf::from(std::env::var_os("HOPPIN_HOP_TRANSFORMS").unwrap());
    let source = project.join("0058-flattener.hpl");
    let test_path = project.join("metadata/unit-test/0058-flattener UNIT.json");
    let test = crate::import_test::import_test(&test_path).unwrap();
    let converted = import::import(&source, &[]).unwrap();
    std::fs::write(
        crate::import_wf::imported_name(&source.to_string_lossy()),
        converted.definition.to_toml(),
    )
    .unwrap();
    let params = vec![(
        "PROJECT_HOME".into(),
        project.to_string_lossy().into_owned(),
    )];
    let failures = hoppin_engine::unit_test::run(&test.test, &test_path, &params, &[]).unwrap();
    assert!(failures.is_empty(), "{failures:#?}");
}
