//! Import and execute Hop Unique Rows without assuming sorted input.
use crate::{HopFile, Project, import};
use hoppin_core::data::Value;
use hoppin_engine::runner::{self, Capture, RunOptions};
use std::sync::Arc;

#[test]
fn hop_unique_preserves_separate_runs_and_counts() {
    let dir = std::env::temp_dir().join(format!("hoppin-unique-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let xml = r#"<pipeline><info><name>unique</name></info>
    <order><hop><from>input</from><to>unique</to><enabled>Y</enabled></hop>
    <hop><from>unique</from><to>output</to><enabled>Y</enabled></hop></order>
    <transform><name>input</name><type>DataGrid</type><fields><field><name>key</name><type>String</type></field><field><name>value</name><type>String</type></field></fields><data><line><item>a</item><item>first</item></line><line><item>a</item><item>second</item></line><line><item>b</item><item>third</item></line><line><item>a</item><item>last</item></line></data></transform>
    <transform><name>unique</name><type>Unique</type><count_rows>Y</count_rows><count_field>n</count_field><fields><field><name>key</name></field></fields></transform>
    <transform><name>output</name><type>TextFileOutput</type><separator>,</separator><header>Y</header><file><name>result</name><extention>csv</extention></file></transform></pipeline>"#;
    let file = HopFile::parse(xml.as_bytes()).unwrap();
    let result = import::convert(&file, &Project::find(&dir), &dir, &[]).unwrap();
    let toml = result.definition.to_toml();
    assert!(toml.contains("unique-consecutive"));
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
    let rows = capture.rows.lock().unwrap();
    let text = |s: &str| Value::Text(s.into());
    assert_eq!(
        *rows,
        vec![
            vec![text("a"), text("first"), Value::Int(2)],
            vec![text("b"), text("third"), Value::Int(1)],
            vec![text("a"), text("last"), Value::Int(1)]
        ]
    );
    drop(rows);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn hop_unique_case_insensitive_counts_consecutive_codes() {
    let dir = std::env::temp_dir().join(format!("hoppin-unique-case-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let xml = r#"<pipeline><info><name>unique</name></info>
    <order><hop><from>input</from><to>unique</to><enabled>Y</enabled></hop>
    <hop><from>unique</from><to>output</to><enabled>Y</enabled></hop></order>
    <transform><name>input</name><type>DataGrid</type><fields><field><name>key</name><type>String</type></field><field><name>value</name><type>String</type></field></fields><data><line><item>US</item><item>first</item></line><line><item>us</item><item>second</item></line><line><item>EU</item><item>third</item></line><line><item>Us</item><item>last</item></line></data></transform>
    <transform><name>unique</name><type>Unique</type><count_rows>Y</count_rows><count_field>n</count_field><fields><field><name>key</name><case_insensitive>Y</case_insensitive></field></fields></transform>
    <transform><name>output</name><type>TextFileOutput</type><separator>,</separator><header>Y</header><file><name>result</name><extention>csv</extention></file></transform></pipeline>"#;
    let file = HopFile::parse(xml.as_bytes()).unwrap();
    let result = import::convert(&file, &Project::find(&dir), &dir, &[]).unwrap();
    let toml = result.definition.to_toml();
    assert!(toml.contains("unique-consecutive"));
    assert!(toml.contains("ignore-case = [\"key\"]"));
    assert!(result.notes.iter().any(|n| n.contains("ASCII")));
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
    let rows = capture.rows.lock().unwrap();
    let text = |s: &str| Value::Text(s.into());
    assert_eq!(
        *rows,
        vec![
            vec![text("US"), text("first"), Value::Int(2)],
            vec![text("EU"), text("third"), Value::Int(1)],
            vec![text("Us"), text("last"), Value::Int(1)]
        ]
    );
    drop(rows);
    std::fs::remove_dir_all(dir).unwrap();
}
