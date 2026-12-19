use crate::{HopFile, Project, import};
use hoppin_core::data::Value;
use hoppin_engine::runner::{self, Capture, RunOptions};
use std::sync::Arc;

#[test]
fn imported_if_null_by_type_preserves_unselected_types() {
    let dir = std::env::temp_dir().join(format!("hoppin-null-type-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let xml = r#"<pipeline><info><name>finance</name></info>
      <order><hop><from>input</from><to>fill</to><enabled>Y</enabled></hop><hop><from>fill</from><to>output</to><enabled>Y</enabled></hop></order>
      <transform><name>input</name><type>DataGrid</type><fields><field><name>entity</name><type>String</type></field><field><name>amount</name><type>Integer</type></field><field><name>flag</name><type>Boolean</type></field></fields><data><line><item/><item/><item/></line><line><item>A</item><item>12</item><item>Y</item></line></data></transform>
      <transform><name>fill</name><type>IfNull</type><selectFields>N</selectFields><selectValuesType>Y</selectValuesType><valuetypes><valuetype><name>String</name><value>unknown</value></valuetype><valuetype><name>Integer</name><value>0</value></valuetype></valuetypes></transform>
      <transform><name>output</name><type>TextFileOutput</type><separator>,</separator><header>Y</header><file><name>result</name><extention>csv</extention></file></transform></pipeline>"#;
    let file = HopFile::parse(xml.as_bytes()).unwrap();
    let imported = import::convert(&file, &Project::find(&dir), &dir, &[]).unwrap();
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
    let rows = capture.rows.lock().unwrap();
    assert_eq!(
        rows.as_slice(),
        &[
            vec![Value::Text("unknown".into()), Value::Int(0), Value::Null],
            vec![Value::Text("A".into()), Value::Int(12), Value::Bool(true)]
        ]
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
#[ignore = "requires HOPPIN_HOP_TRANSFORMS pointing to a writable copy of the pinned Hop transforms project"]
fn official_if_null_type_golden() {
    let project = std::path::PathBuf::from(std::env::var_os("HOPPIN_HOP_TRANSFORMS").unwrap());
    let source = project.join("0024-if-null-by-type.hpl");
    let test_path = project.join("metadata/unit-test/0024-if-null-by-type UNIT.json");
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

#[test]
fn invalid_modes_are_rejected_and_duplicate_types_use_last_value() {
    let xml = |fields: &str| {
        format!(
            r#"<pipeline><info><name>x</name></info><transform><name>fill</name><type>IfNull</type><selectValuesType>Y</selectValuesType>{fields}</transform></pipeline>"#
        )
    };
    let invalid = HopFile::parse(xml("<valuetypes><valuetype><name>Integer</name><set_type_empty_string>Y</set_type_empty_string></valuetype></valuetypes>").as_bytes()).unwrap();
    let error = super::value_type_null::import(&invalid.steps[0], &mut Vec::new()).unwrap_err();
    assert!(error.contains("only supported for String"), "{error}");
    let duplicate = HopFile::parse(xml("<valuetypes><valuetype><name>Integer</name><value>9</value></valuetype><valuetype><name>Integer</name><value>0</value></valuetype></valuetypes>").as_bytes()).unwrap();
    let steps = super::value_type_null::import(&duplicate.steps[0], &mut Vec::new()).unwrap();
    let hoppin_engine::definition::StepKind::IfNullType { values } = &steps[0].kind else {
        panic!("expected IfNullType")
    };
    assert_eq!(values, &[("Integer".into(), "0".into())]);
}
