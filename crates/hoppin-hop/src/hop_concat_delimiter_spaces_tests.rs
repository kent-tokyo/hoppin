use crate::{HopFile, Project, import};
use hoppin_core::data::Value;
use hoppin_engine::runner::{self, Capture, RunOptions};
use std::sync::Arc;

#[test]
fn concat_fields_preserves_spaced_separators_and_enclosures() {
    let dir = std::env::temp_dir().join(format!("hoppin-concat-delimiters-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for (sep, enc, forced, expected) in [
        (" ", "", "N", "Tokyo Japan"),
        (" | ", "", "N", "Tokyo | Japan"),
        (";", " ", "Y", " Tokyo ; Japan "),
    ] {
        let xml = format!(
            r#"<pipeline><info><name>finance</name></info>
          <order><hop><from>input</from><to>join</to><enabled>Y</enabled></hop><hop><from>join</from><to>output</to><enabled>Y</enabled></hop></order>
          <transform><name>input</name><type>DataGrid</type><fields><field><name>city</name><type>String</type></field><field><name>country</name><type>String</type></field></fields><data><line><item>Tokyo</item><item>Japan</item></line></data></transform>
          <transform><name>join</name><type>ConcatFields</type><ConcatFields><targetFieldName>line</targetFieldName><removeSelectedFields>N</removeSelectedFields></ConcatFields><separator>{sep}</separator><enclosure>{enc}</enclosure><force_enclosure>{forced}</force_enclosure><fields><field><name>city</name></field><field><name>country</name></field></fields></transform>
          <transform><name>output</name><type>TextFileOutput</type><separator>,</separator><header>Y</header><file><name>result</name><extention>csv</extention></file></transform></pipeline>"#
        );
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
            vec![vec![
                Value::Text("Tokyo".into()),
                Value::Text("Japan".into()),
                Value::Text(expected.into())
            ]]
        );
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
#[ignore = "requires HOPPIN_HOP_TRANSFORMS pointing to a writable copy of the pinned Hop transforms project"]
fn official_concat_fields_golden() {
    let project = std::path::PathBuf::from(std::env::var_os("HOPPIN_HOP_TRANSFORMS").unwrap());
    for name in ["0004-concat-fields", "0076-concat-fields-with-enclosure"] {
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
