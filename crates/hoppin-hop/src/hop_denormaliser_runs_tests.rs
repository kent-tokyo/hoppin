use crate::{HopFile, Project, import};
use hoppin_core::data::Value;
use hoppin_engine::runner::{self, Capture, RunOptions};
use std::sync::Arc;

#[test]
fn imported_denormaliser_preserves_consecutive_groups() {
    let dir = std::env::temp_dir().join(format!("hoppin-denormaliser-runs-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for grouped in [true, false] {
        let group = if grouped {
            "<group><field><name>entity</name></field></group>"
        } else {
            "<group/>"
        };
        let xml = format!(
            r#"<pipeline><info><name>finance</name></info>
        <order><hop><from>input</from><to>pivot</to><enabled>Y</enabled></hop><hop><from>pivot</from><to>output</to><enabled>Y</enabled></hop></order>
        <transform><name>input</name><type>DataGrid</type><fields><field><name>entity</name><type>String</type></field><field><name>month</name><type>String</type></field><field><name>amount</name><type>Integer</type></field></fields><data><line><item>A</item><item>Jan</item><item>10</item></line><line><item>B</item><item>Jan</item><item>20</item></line><line><item>A</item><item>Jan</item><item>30</item></line></data></transform>
        <transform><name>pivot</name><type>Denormaliser</type><key_field>month</key_field>{group}<fields><field><field_name>amount</field_name><key_value>Jan</key_value><target_name>jan</target_name><target_aggregation_type>SUM</target_aggregation_type></field></fields></transform>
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
        let rows = capture.rows.lock().unwrap();
        let expected = if grouped {
            vec![("A", 10), ("B", 20), ("A", 30)]
        } else {
            vec![("A", 60)]
        };
        assert_eq!(
            *rows,
            expected
                .into_iter()
                .map(|(e, n)| vec![Value::Text(e.into()), Value::Int(n)])
                .collect::<Vec<_>>()
        );
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
#[ignore = "requires HOPPIN_HOP_TRANSFORMS pointing to a writable copy of the pinned Hop transforms project"]
fn official_denormaliser_golden() {
    let project = std::path::PathBuf::from(std::env::var_os("HOPPIN_HOP_TRANSFORMS").unwrap());
    let source = project.join("0021-row-denormaliser.hpl");
    let test_path = project.join("metadata/unit-test/0021-row-denormaliser UNIT.json");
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
