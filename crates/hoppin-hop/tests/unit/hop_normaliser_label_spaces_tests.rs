use crate::{HopFile, Project, import};
use hoppin_core::data::Value;
use hoppin_engine::runner::{self, Capture, RunOptions};
use std::sync::Arc;

#[test]
fn normaliser_preserves_distinct_padded_finance_labels() {
    let dir = std::env::temp_dir().join(format!(
        "hoppin-normaliser-label-spaces-{}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let xml = r#"<pipeline><info><name>finance</name></info>
      <order><hop><from>input</from><to>normalise</to><enabled>Y</enabled></hop><hop><from>normalise</from><to>output</to><enabled>Y</enabled></hop></order>
      <transform><name>input</name><type>DataGrid</type><fields><field><name>entity</name><type>String</type></field><field><name>actual_padded</name><type>Integer</type></field><field><name>actual_plain</name><type>Integer</type></field></fields><data><line><item>A</item><item>10</item><item>20</item></line></data></transform>
      <transform><name>normalise</name><type>Normaliser</type><typefield>category</typefield><fields>
        <field><name>actual_padded</name><value> actual </value><norm>amount</norm></field>
        <field><name>actual_plain</name><value>actual</value><norm>amount</norm></field>
      </fields></transform>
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
    assert_eq!(
        *capture.rows.lock().unwrap(),
        vec![
            vec![
                Value::Text("A".into()),
                Value::Text(" actual ".into()),
                Value::Int(10)
            ],
            vec![
                Value::Text("A".into()),
                Value::Text("actual".into()),
                Value::Int(20)
            ],
        ]
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
#[ignore = "requires HOPPIN_HOP_TRANSFORMS pointing to a writable copy of the pinned Hop transforms project"]
fn official_normaliser_golden() {
    let project = std::path::PathBuf::from(std::env::var_os("HOPPIN_HOP_TRANSFORMS").unwrap());
    for name in [
        "0020-row-normaliser-single-target",
        "0020-row-normaliser-multiple-targets",
        "0020-row-normaliser-mixed-types",
    ] {
        let source = project.join(format!("{name}.hpl"));
        let test_path = project.join(format!("metadata/unit-test/{name} UNIT.json"));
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
        assert!(failures.is_empty(), "{name}: {failures:#?}");
    }
}
