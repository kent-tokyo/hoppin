//! Hop Sort Rows unique compares the configured sort keys.
use crate::{HopFile, Project, import};
use hoppin_core::data::Value;
use hoppin_engine::{
    definition::StepKind,
    runner::{self, Capture, RunOptions},
};
use std::sync::Arc;

#[test]
fn sorted_unique_respects_case_per_key_in_memory_and_on_disk() {
    let dir = std::env::temp_dir().join(format!("hoppin-sort-unique-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let xml = r#"<pipeline><info><name>sort</name></info><order><hop><from>input</from><to>sort</to><enabled>Y</enabled></hop><hop><from>sort</from><to>output</to><enabled>Y</enabled></hop></order>
    <transform><name>input</name><type>DataGrid</type><fields><field><name>entity</name><type>String</type></field><field><name>account</name><type>String</type></field><field><name>value</name><type>String</type></field></fields><data>
    <line><item>US</item><item>A</item><item>first</item></line><line><item>us</item><item>A</item><item>duplicate</item></line><line><item>US</item><item>a</item><item>different</item></line><line><item>JP</item><item>A</item><item>japan</item></line><line><item>jp</item><item>A</item><item>duplicate</item></line></data></transform>
    <transform><name>sort</name><type>SortRows</type><unique_rows>Y</unique_rows><fields><field><name>entity</name><ascending>Y</ascending><case_sensitive>N</case_sensitive></field><field><name>account</name><ascending>Y</ascending><case_sensitive>Y</case_sensitive></field></fields></transform>
    <transform><name>output</name><type>TextFileOutput</type><separator>,</separator><header>Y</header><file><name>out</name><extention>csv</extention></file></transform></pipeline>"#;
    let imported = import::convert(
        &HopFile::parse(xml.as_bytes()).unwrap(),
        &Project::find(&dir),
        &dir,
        &[],
    )
    .unwrap();
    assert!(imported.notes.iter().any(|n| n.contains("ASCII")));
    let toml = imported.definition.to_toml();
    assert!(
        toml.contains("unique-consecutive") && toml.contains("ignore-case"),
        "{toml}"
    );
    for spill in [false, true] {
        let mut definition = hoppin_engine::definition::parse(&toml).unwrap();
        if spill {
            let sort = definition
                .steps
                .iter_mut()
                .find(|s| s.name == "sort")
                .unwrap();
            let StepKind::Sort { memory, .. } = &mut sort.kind else {
                panic!("expected sort")
            };
            *memory = Some("128B".into());
        }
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
        assert_eq!(rows.len(), 3);
        let entity = schema.index_of("entity").unwrap();
        let account = schema.index_of("account").unwrap();
        let keys: Vec<(String, String)> = rows
            .iter()
            .map(|r| {
                (
                    r[entity].to_string().to_ascii_lowercase(),
                    r[account].to_string(),
                )
            })
            .collect();
        assert_eq!(
            keys,
            [
                ("jp".into(), "A".into()),
                ("us".into(), "A".into()),
                ("us".into(), "a".into())
            ]
        );
        assert!(
            rows.iter()
                .any(|r| r[schema.index_of("value").unwrap()] == Value::Text("different".into()))
        );
    }
    let sensitive = xml.replace(
        "<case_sensitive>N</case_sensitive>",
        "<case_sensitive>Y</case_sensitive>",
    );
    let converted = import::convert(
        &HopFile::parse(sensitive.as_bytes()).unwrap(),
        &Project::find(&dir),
        &dir,
        &[],
    )
    .unwrap();
    let capture = Arc::new(Capture::new("output"));
    runner::run(
        &converted.definition,
        &RunOptions {
            base_dir: dir.clone(),
            capture: Some(capture.clone()),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(capture.rows.lock().unwrap().len(), 5);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn case_insensitive_unique_rejects_non_ascii_keys() {
    let dir = std::env::temp_dir().join(format!("hoppin-sort-unicode-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let xml = r#"<pipeline><info><name>sort</name></info><order><hop><from>input</from><to>sort</to><enabled>Y</enabled></hop><hop><from>sort</from><to>output</to><enabled>Y</enabled></hop></order>
    <transform><name>input</name><type>DataGrid</type><fields><field><name>entity</name><type>String</type></field></fields><data><line><item>東京</item></line></data></transform>
    <transform><name>sort</name><type>SortRows</type><unique_rows>Y</unique_rows><fields><field><name>entity</name><ascending>Y</ascending><case_sensitive>N</case_sensitive></field></fields></transform>
    <transform><name>output</name><type>TextFileOutput</type><separator>,</separator><header>Y</header><file><name>out</name><extention>csv</extention></file></transform></pipeline>"#;
    let imported = import::convert(
        &HopFile::parse(xml.as_bytes()).unwrap(),
        &Project::find(&dir),
        &dir,
        &[],
    )
    .unwrap();
    let err = runner::run(
        &imported.definition,
        &RunOptions {
            base_dir: dir.clone(),
            ..Default::default()
        },
    )
    .unwrap_err();
    assert!(err.to_string().contains("ASCII"), "{err}");
    std::fs::remove_dir_all(dir).unwrap();
}
