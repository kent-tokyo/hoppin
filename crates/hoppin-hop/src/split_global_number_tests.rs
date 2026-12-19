//! Hop Split Field to Rows with a pipeline-wide sequence.
use crate::{HopFile, Project, import};
use hoppin_core::data::Value;
use hoppin_engine::runner::{self, Capture, RunOptions};
use std::sync::Arc;

#[test]
fn globally_numbers_split_rows_including_empty_and_null_inputs() {
    let dir = std::env::temp_dir().join(format!("hoppin-split-global-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for (reset, exclude) in [("N", "N"), ("N", "Y"), ("Y", "N")] {
        let xml = format!(
            r#"<pipeline><info><name>split</name></info>
        <order><hop><from>input</from><to>split</to><enabled>Y</enabled></hop><hop><from>split</from><to>output</to><enabled>Y</enabled></hop></order>
        <transform><name>input</name><type>DataGrid</type><fields><field><name>entity</name><type>String</type></field><field><name>source</name><type>String</type></field></fields><data><line><item>A</item><item>a,b,</item></line><line><item>B</item><item>c</item></line><line><item>C</item><item/></line></data></transform>
        <transform><name>split</name><type>SplitFieldToRows3</type><splitfield>source</splitfield><delimiter>,</delimiter><newfield>item</newfield><rownum>Y</rownum><rownum_field>line</rownum_field><resetrownumber>{reset}</resetrownumber><exclude_split_field>{exclude}</exclude_split_field><delimiter_is_regex>N</delimiter_is_regex></transform>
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
        let schema = capture.schema.lock().unwrap().clone().unwrap();
        assert_eq!(schema.index_of("source").is_some(), exclude == "N");
        let rows = capture.rows.lock().unwrap();
        assert_eq!(rows.len(), 5);
        let numbers = rows
            .iter()
            .map(|r| r[schema.index_of("line").unwrap()].clone())
            .collect::<Vec<_>>();
        let expected = if reset == "Y" {
            [1, 2, 3, 1, 1]
        } else {
            [1, 2, 3, 4, 5]
        };
        assert_eq!(numbers, expected.map(Value::Int));
        let values = rows
            .iter()
            .map(|r| r[schema.index_of("item").unwrap()].clone())
            .collect::<Vec<_>>();
        if reset == "N" {
            assert_eq!(
                values,
                ["a", "b", "", "c", ""].map(|s| Value::Text(s.into()))
            );
        }
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn missing_row_number_name_is_reported() {
    let xml = r#"<pipeline><info><name>x</name></info><transform><name>s</name><type>SplitFieldToRows3</type><splitfield>x</splitfield><delimiter>,</delimiter><newfield>part</newfield><rownum>Y</rownum><resetrownumber>N</resetrownumber></transform></pipeline>"#;
    let file = HopFile::parse(xml.as_bytes()).unwrap();
    assert!(
        super::split_to_rows(&file.steps[0])
            .unwrap_err()
            .contains("no row number field")
    );
}

#[test]
#[ignore = "requires HOPPIN_HOP_TRANSFORMS pointing to a writable copy of the pinned Hop transforms project"]
fn official_split_rows_per_input_golden_regression() {
    let project = std::path::PathBuf::from(std::env::var_os("HOPPIN_HOP_TRANSFORMS").unwrap());
    for name in [
        "0019-split-field-to-rows-basic",
        "0019-split-field-to-rows-enclosure",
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

#[test]
fn global_number_may_reuse_the_removed_input_field_name() {
    let dir =
        std::env::temp_dir().join(format!("hoppin-split-global-reuse-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let xml = r#"<pipeline><info><name>split</name></info>
    <order><hop><from>input</from><to>split</to><enabled>Y</enabled></hop><hop><from>split</from><to>output</to><enabled>Y</enabled></hop></order>
    <transform><name>input</name><type>DataGrid</type><fields><field><name>source</name><type>String</type></field></fields><data><line><item>a,b</item></line></data></transform>
    <transform><name>split</name><type>SplitFieldToRows3</type><splitfield>source</splitfield><delimiter>,</delimiter><newfield>item</newfield><rownum>Y</rownum><rownum_field>source</rownum_field><resetrownumber>N</resetrownumber><exclude_split_field>Y</exclude_split_field></transform>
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
    let schema = capture.schema.lock().unwrap().clone().unwrap();
    assert_eq!(schema.names().collect::<Vec<_>>(), ["item", "source"]);
    let rows = capture.rows.lock().unwrap();
    assert_eq!(
        rows.as_slice(),
        &[
            vec![Value::Text("a".into()), Value::Int(1)],
            vec![Value::Text("b".into()), Value::Int(2)]
        ]
    );
    std::fs::remove_dir_all(dir).unwrap();
}
