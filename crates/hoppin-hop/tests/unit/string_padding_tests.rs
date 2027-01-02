//! Hop String Operations padding uses the complete filler string.
use crate::{HopFile, Project, import};
use hoppin_core::data::Value;
use hoppin_engine::runner::{self, Capture, RunOptions};
use std::sync::Arc;

#[test]
fn imported_padding_keeps_multicharacter_filler_and_spaces() {
    let dir = std::env::temp_dir().join(format!("hoppin-hop-padding-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let xml = r#"<pipeline><info><name>padding</name></info><order><hop><from>input</from><to>pad</to><enabled>Y</enabled></hop><hop><from>pad</from><to>output</to><enabled>Y</enabled></hop></order>
    <transform><name>input</name><type>DataGrid</type><fields><field><name>code</name><type>String</type></field></fields><data><line><item>12</item></line></data></transform>
    <transform><name>pad</name><type>StringOperations</type><fields>
    <field><in_stream_name>code</in_stream_name><out_stream_name>left</out_stream_name><padding_type>left</padding_type><pad_len>5</pad_len><pad_char>ab</pad_char></field>
    <field><in_stream_name>code</in_stream_name><out_stream_name>right</out_stream_name><padding_type>right</padding_type><pad_len>5</pad_len><pad_char>ab</pad_char></field>
    <field><in_stream_name>code</in_stream_name><out_stream_name>space</out_stream_name><padding_type>left</padding_type><pad_len>5</pad_len><pad_char> 0</pad_char></field>
    </fields></transform><transform><name>output</name><type>TextFileOutput</type><separator>,</separator><header>Y</header><file><name>out</name><extention>csv</extention></file><fields><field><name>code</name></field><field><name>left</name></field><field><name>right</name></field><field><name>space</name></field></fields></transform></pipeline>"#;
    let imported = import::convert(
        &HopFile::parse(xml.as_bytes()).unwrap(),
        &Project::find(&dir),
        &dir,
        &[],
    )
    .unwrap();
    assert!(imported.notes.iter().any(|n| n.contains("UTF-16")));
    let definition = hoppin_engine::definition::parse(&imported.definition.to_toml()).unwrap();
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
    for (name, value) in [("left", "bab12"), ("right", "12aba"), ("space", "0 012")] {
        assert_eq!(
            rows[0][schema.index_of(name).unwrap()],
            Value::Text(value.into())
        );
    }
    drop(rows);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
#[ignore = "requires HOPPIN_HOP_TRANSFORMS pointing to a writable copy of the pinned Hop transforms project"]
fn official_string_operations_golden() {
    let project = std::path::PathBuf::from(std::env::var_os("HOPPIN_HOP_TRANSFORMS").unwrap());
    let source = project.join("0086-string-operations.hpl");
    let test_path = project.join("metadata/unit-test/0086-string-operations UNIT.json");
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
