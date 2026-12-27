//! Hop Repeat Fields indicator behavior across group boundaries.
use crate::{HopFile, Project, import};
use hoppin_core::data::Value;
use hoppin_engine::runner::{self, Capture, RunOptions};
use std::sync::Arc;

#[test]
fn import_keeps_first_group_value_before_indicator_matches() {
    let dir = std::env::temp_dir().join(format!("hoppin-repeat-indicator-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let xml = r#"<pipeline><info><name>repeat</name></info><order><hop><from>input</from><to>repeat</to><enabled>Y</enabled></hop><hop><from>repeat</from><to>output</to><enabled>Y</enabled></hop></order>
    <transform><name>input</name><type>DataGrid</type><fields><field><name>entity</name><type>String</type></field><field><name>source</name><type>String</type></field><field><name>marker</name><type>String</type></field></fields><data>
      <line><item>JP</item><item>first</item><item>B</item></line><line><item>JP</item><item>ignored</item><item>B</item></line><line><item>JP</item><item>updated</item><item>A</item></line><line><item>US</item><item>initial</item><item>B</item></line>
    </data></transform><transform><name>repeat</name><type>RepeatFields</type><group_fields><group_field>entity</group_field></group_fields><repeats><field><source_field>source</source_field><target_field>result</target_field><type>current_when_indicated</type><indicator_field_name>marker</indicator_field_name><indicator_value>A</indicator_value></field></repeats></transform>
    <transform><name>output</name><type>TextFileOutput</type><separator>,</separator><header>Y</header><file><name>out</name><extention>csv</extention></file></transform></pipeline>"#;
    let imported = import::convert(
        &HopFile::parse(xml.as_bytes()).unwrap(),
        &Project::find(&dir),
        &dir,
        &[],
    )
    .unwrap();
    assert!(imported.notes.iter().any(|n| n.contains("text indicator")));
    let toml = imported.definition.to_toml();
    assert!(toml.contains("hop-indicator = \"marker\""), "{toml}");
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
    let i = schema.index_of("result").unwrap();
    assert_eq!(
        rows.iter().map(|row| row[i].clone()).collect::<Vec<_>>(),
        ["first", "first", "updated", "initial"].map(|v| Value::Text(v.into()))
    );
    drop(rows);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
#[ignore = "requires HOPPIN_HOP_TRANSFORMS pointing to a writable copy of the pinned Hop transforms project"]
fn official_repeat_indicator_golden() {
    let project = std::path::PathBuf::from(std::env::var_os("HOPPIN_HOP_TRANSFORMS").unwrap());
    let source = project.join("0082-repeat-fields-current-when-indicated.hpl");
    let test_path =
        project.join("metadata/unit-test/0082-repeat-fields-current-when-indicated UNIT.json");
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
