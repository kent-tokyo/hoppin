//! Hop Value Mapper preserves whitespace in mapping values.
use crate::{HopFile, Project, import};
use hoppin_core::data::Value;
use hoppin_engine::runner::{self, Capture, RunOptions};
use std::sync::Arc;

#[test]
fn imported_mapper_distinguishes_padded_codes_and_preserves_targets() {
    let dir = std::env::temp_dir().join(format!("hoppin-value-map-space-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let xml = r#"<pipeline><info><name>mapping</name></info><order><hop><from>input</from><to>map</to><enabled>Y</enabled></hop><hop><from>map</from><to>output</to><enabled>Y</enabled></hop></order>
    <transform><name>input</name><type>DataGrid</type><fields><field><name>code</name><type>String</type></field></fields><data><line><item> X </item></line><line><item>X</item></line><line><item> </item></line><line><item>unknown</item></line></data></transform>
    <transform><name>map</name><type>ValueMapper</type><field_to_use>code</field_to_use><target_field>category</target_field><keep_original_value_on_non_match>N</keep_original_value_on_non_match><non_match_default> 未分類 </non_match_default><fields>
    <field><source_value> X </source_value><target_value> 連結 </target_value></field><field><source_value>X</source_value><target_value>単体</target_value></field><field><source_value> </source_value><target_value> 空白 </target_value></field>
    </fields></transform><transform><name>output</name><type>TextFileOutput</type><separator>,</separator><header>Y</header><file><name>out</name><extention>csv</extention></file><fields><field><name>code</name></field><field><name>category</name></field></fields></transform></pipeline>"#;
    let imported = import::convert(
        &HopFile::parse(xml.as_bytes()).unwrap(),
        &Project::find(&dir),
        &dir,
        &[],
    )
    .unwrap();
    let toml = imported.definition.to_toml();
    assert!(toml.contains(" X ") && toml.contains(" 未分類 "), "{toml}");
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
    let at = schema.index_of("category").unwrap();
    assert_eq!(
        rows.iter().map(|r| r[at].clone()).collect::<Vec<_>>(),
        [" 連結 ", "単体", " 空白 ", " 未分類 "].map(|s| Value::Text(s.into()))
    );
    drop(rows);
    let blank_default = xml.replace(
        "<non_match_default> 未分類 </non_match_default>",
        "<non_match_default> </non_match_default>",
    );
    let imported = import::convert(
        &HopFile::parse(blank_default.as_bytes()).unwrap(),
        &Project::find(&dir),
        &dir,
        &[],
    )
    .unwrap();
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
    assert_eq!(
        capture.rows.lock().unwrap()[3][schema.index_of("category").unwrap()],
        Value::Text(" ".into())
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
#[ignore = "requires HOPPIN_HOP_TRANSFORMS pointing to a writable copy of the pinned Hop transforms project"]
fn official_value_mapper_golden() {
    let project = std::path::PathBuf::from(std::env::var_os("HOPPIN_HOP_TRANSFORMS").unwrap());
    for name in ["0045-value-mapper", "0045-value-mapper-empty-string"] {
        let source = project.join(format!("{name}.hpl"));
        let test_path = project.join(format!("metadata/unit-test/{name} UNIT.json"));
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
        assert!(failures.is_empty(), "{name}: {failures:#?}");
    }
}
