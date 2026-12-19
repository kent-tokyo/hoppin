//! End-to-end checks for Hop Get File Names exclusion masks.
use crate::{HopFile, Project, import};
use hoppin_core::data::Value;
use hoppin_engine::runner::{self, Capture, RunOptions};
use std::sync::Arc;

#[test]
fn exclude_mask_uses_full_names_and_still_visits_excluded_folders() {
    let dir = std::env::temp_dir().join(format!("hoppin-getfiles-exclude-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("data/skip")).unwrap();
    for file in ["a", "ab", "abc", "notes.txt", "skip/keep.txt"] {
        std::fs::write(dir.join("data").join(file), "x").unwrap();
    }
    let xml = r#"<pipeline><info><name>files</name></info>
      <order><hop><from>list</from><to>output</to><enabled>Y</enabled></hop></order>
      <transform><name>list</name><type>GetFileNames</type>
      <file><name>data</name><filemask></filemask><exclude_filemask>a|ab|skip</exclude_filemask>
      <include_subfolders>Y</include_subfolders></file>
      <filter><filterfiletype>all_files</filterfiletype></filter></transform>
      <transform><name>output</name><type>TextFileOutput</type><separator>,</separator><header>Y</header><file><name>result</name><extention>csv</extention></file></transform></pipeline>"#;
    let hop = HopFile::parse(xml.as_bytes()).unwrap();
    let imported = import::convert(&hop, &Project::find(&dir), &dir, &[]).unwrap();
    let toml = imported.definition.to_toml();
    assert!(toml.contains("exclude-regex = \"a|ab|skip\""), "{toml}");
    let def = hoppin_engine::definition::parse(&toml).unwrap();
    assert_eq!(def.to_toml(), toml);
    let capture = Arc::new(Capture::new("output"));
    runner::run(
        &def,
        &RunOptions {
            base_dir: dir.clone(),
            capture: Some(capture.clone()),
            ..Default::default()
        },
    )
    .unwrap();
    let schema = capture.schema.lock().unwrap().clone().unwrap();
    let index = schema.index_of("short_filename").unwrap();
    let mut names: Vec<String> = capture
        .rows
        .lock()
        .unwrap()
        .iter()
        .map(|row| {
            let Value::Text(value) = &row[index] else {
                panic!("expected filename")
            };
            value.clone()
        })
        .collect();
    names.sort();
    assert_eq!(names, ["abc", "keep.txt", "notes.txt"]);
    let invalid = xml.replace("a|ab|skip", "(?&lt;=a)b");
    let invalid = HopFile::parse(invalid.as_bytes()).unwrap();
    let error = import::convert(&invalid, &Project::find(&dir), &dir, &[])
        .err()
        .unwrap();
    assert!(error.to_string().contains("exclude mask"), "{error}");
    std::fs::remove_dir_all(dir).unwrap();
}
