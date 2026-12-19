use crate::{HopFile, Project, import};
use hoppin_core::data::Value;
use hoppin_engine::runner::{self, Capture, RunOptions};
use std::sync::Arc;

#[test]
fn import_copy_fields_executes_in_hop_order() {
    let dir = std::env::temp_dir().join(format!("hoppin-set-field-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    // Ordering matters: first A <- C, then B <- A (the modified value).
    let xml = r#"<pipeline><info><name>copy</name></info>
    <order><hop><from>input</from><to>copy</to><enabled>Y</enabled></hop><hop><from>copy</from><to>output</to><enabled>Y</enabled></hop></order>
    <transform><name>input</name><type>DataGrid</type><fields><field><name>A</name><type>String</type></field><field><name>B</name><type>String</type></field><field><name>C</name><type>String</type></field></fields><data><line><item>old</item><item>prior</item><item>new</item></line></data></transform>
    <transform><name>copy</name><type>SetValueField</type><fields><field><name>A</name><replaceby>C</replaceby></field><field><name>B</name><replaceby>A</replaceby></field></fields></transform>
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
    assert_eq!(schema.names().collect::<Vec<_>>(), ["A", "B", "C"]);
    let rows = capture.rows.lock().unwrap();
    assert_eq!(rows.as_slice(), &[vec![Value::Text("new".into()); 3]]);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
#[ignore = "requires HOPPIN_HOP_TRANSFORMS pointing to a writable copy of the pinned Hop transforms project"]
fn official_set_field_golden() {
    let project = std::path::PathBuf::from(std::env::var_os("HOPPIN_HOP_TRANSFORMS").unwrap());
    let source = project.join("0028-set-field-value.hpl");
    let test_path = project.join("metadata/unit-test/0028-set-field-value UNIT.json");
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
