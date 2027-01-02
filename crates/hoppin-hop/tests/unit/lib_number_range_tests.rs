use crate::{HopFile, Project, import};
use hoppin_core::data::Value;
use hoppin_engine::runner::{self, Capture, RunOptions};
use std::sync::Arc;

#[test]
fn number_range_import_executes_finance_brackets() {
    let dir = std::env::temp_dir().join(format!("hoppin-range-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let xml = r#"<pipeline><info><name>finance</name></info>
    <order><hop><from>input</from><to>classify</to><enabled>Y</enabled></hop><hop><from>classify</from><to>output</to><enabled>Y</enabled></hop></order>
    <transform><name>input</name><type>DataGrid</type><fields><field><name>amount</name><type>Integer</type></field></fields><data><line><item>4</item></line><line><item>5</item></line><line><item>10</item></line><line><item>20</item></line></data></transform>
    <transform><name>classify</name><type>NumberRange</type><inputField>amount</inputField><outputField>band</outputField><fallBackValue>other</fallBackValue><rules><rule><lower_bound>0</lower_bound><upper_bound>10</upper_bound><value>small</value></rule><rule><lower_bound>5</lower_bound><upper_bound>20</upper_bound><value>review</value></rule></rules></transform>
    <transform><name>output</name><type>TextFileOutput</type><separator>,</separator><header>Y</header><file><name>result</name><extention>csv</extention></file><fields><field><name>amount</name></field><field><name>band</name></field></fields></transform></pipeline>"#;
    let file = HopFile::parse(xml.as_bytes()).unwrap();
    let imported = import::convert(&file, &Project::find(&dir), &dir, &[]).unwrap();
    assert!(imported.notes.iter().any(|n| n.contains("floating-point")));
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
    let i = schema.index_of("band").unwrap();
    assert_eq!(
        rows.iter().map(|r| r[i].clone()).collect::<Vec<_>>(),
        ["small", "small,review", "review", "other"].map(|s| Value::Text(s.into()))
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn invalid_range_is_reported() {
    let xml = r#"<pipeline><info><name>x</name></info><transform><name>range</name><type>NumberRange</type><inputField>amount</inputField><outputField>band</outputField><rules><rule><lower_bound>bad</lower_bound><upper_bound>10</upper_bound><value>x</value></rule></rules></transform></pipeline>"#;
    let file = HopFile::parse(xml.as_bytes()).unwrap();
    let dir = std::env::temp_dir();
    let error = import::convert(&file, &Project::find(&dir), &dir, &[]).unwrap_err();
    assert!(error.contains("invalid lower_bound"), "{error}");
}

#[test]
#[ignore = "requires HOPPIN_HOP_TRANSFORMS pointing to a writable copy of the pinned Hop transforms project"]
fn official_number_range_golden() {
    let project = std::path::PathBuf::from(std::env::var_os("HOPPIN_HOP_TRANSFORMS").unwrap());
    let source = project.join("0023-number-range.hpl");
    let test_path = project.join("metadata/unit-test/0023-number-range UNIT.json");
    let imported_test = crate::import_test::import_test(&test_path).unwrap();
    let imported = import::import(&source, &[]).unwrap();
    let target = crate::import_wf::imported_name(&source.to_string_lossy());
    std::fs::write(target, imported.definition.to_toml()).unwrap();
    let params = vec![(
        "PROJECT_HOME".into(),
        project.to_string_lossy().into_owned(),
    )];
    let failures =
        hoppin_engine::unit_test::run(&imported_test.test, &test_path, &params, &[]).unwrap();
    assert!(failures.is_empty(), "{failures:#?}");
}
