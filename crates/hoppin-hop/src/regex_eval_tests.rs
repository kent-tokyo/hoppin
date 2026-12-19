//! Import and execution checks for Hop Regex Evaluation.
use crate::{HopFile, Project, import};
use hoppin_core::data::Value;
use hoppin_engine::runner::{self, Capture, RunOptions};
use std::sync::Arc;

#[test]
fn imported_regex_uses_full_match_captures_and_null_defaults() {
    let dir = std::env::temp_dir().join(format!("hoppin-regex-eval-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let xml = r#"<pipeline><info><name>regex</name></info>
      <order><hop><from>input</from><to>regex</to><enabled>Y</enabled></hop><hop><from>regex</from><to>output</to><enabled>Y</enabled></hop></order>
      <transform><name>input</name><type>DataGrid</type><fields><field><name>source</name><type>String</type></field></fields>
      <data><line><item>Axy</item></line><line><item>zAxy</item></line><line><item/></line></data></transform>
      <transform><name>regex</name><type>RegexEval</type><matcher>source</matcher><script>(a)(.*)</script>
      <caseinsensitive>Y</caseinsensitive><allowcapturegroups>Y</allowcapturegroups><replacefields>N</replacefields>
      <resultfieldname>matches</resultfieldname><fields><field><name>prefix</name><type>String</type></field><field><name>suffix</name><type>String</type></field></fields></transform>
      <transform><name>output</name><type>TextFileOutput</type><separator>,</separator><header>Y</header><file><name>result</name><extention>csv</extention></file></transform></pipeline>"#;
    let hop = HopFile::parse(xml.as_bytes()).unwrap();
    let imported = import::convert(&hop, &Project::find(&dir), &dir, &[]).unwrap();
    let def = hoppin_engine::definition::parse(&imported.definition.to_toml()).unwrap();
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
    let rows = capture.rows.lock().unwrap();
    let get = |row: usize, column: &str| rows[row][schema.index_of(column).unwrap()].clone();
    assert_eq!(get(0, "matches"), Value::Bool(true));
    assert_eq!(get(0, "prefix"), Value::Text("A".into()));
    assert_eq!(get(0, "suffix"), Value::Text("xy".into()));
    for i in [1, 2] {
        assert_eq!(get(i, "matches"), Value::Bool(false));
        assert_eq!(get(i, "prefix"), Value::Null);
        assert_eq!(get(i, "suffix"), Value::Null);
    }
    drop(rows);
    // Hop permits replacing the matcher itself when no captures need it later.
    let replace_input = xml
        .replace(
            "<allowcapturegroups>Y</allowcapturegroups>",
            "<allowcapturegroups>N</allowcapturegroups>",
        )
        .replace(
            "<replacefields>N</replacefields>",
            "<replacefields>Y</replacefields>",
        )
        .replace(
            "<resultfieldname>matches</resultfieldname>",
            "<resultfieldname>source</resultfieldname>",
        );
    let hop = HopFile::parse(replace_input.as_bytes()).unwrap();
    let imported = import::convert(&hop, &Project::find(&dir), &dir, &[]).unwrap();
    let def = hoppin_engine::definition::parse(&imported.definition.to_toml()).unwrap();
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
    let index = schema.index_of("source").unwrap();
    let rows = capture.rows.lock().unwrap();
    assert_eq!(
        rows.iter().map(|r| r[index].clone()).collect::<Vec<_>>(),
        [Value::Bool(true), Value::Bool(false), Value::Bool(false)]
    );
    drop(rows);
    let spaced = xml
        .replace("<item>Axy</item>", "<item> Axy </item>")
        .replace("<script>(a)(.*)</script>", "<script> (a)(.*) </script>");
    let hop = HopFile::parse(spaced.as_bytes()).unwrap();
    let imported = import::convert(&hop, &Project::find(&dir), &dir, &[]).unwrap();
    let def = hoppin_engine::definition::parse(&imported.definition.to_toml()).unwrap();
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
    assert_eq!(
        capture.rows.lock().unwrap()[0][schema.index_of("matches").unwrap()],
        Value::Bool(true)
    );
    let replace = xml.replace(
        "<replacefields>N</replacefields>",
        "<replacefields>Y</replacefields>",
    );
    let bad = HopFile::parse(replace.as_bytes()).unwrap();
    assert!(import::convert(&bad, &Project::find(&dir), &dir, &[]).is_err());
    let null_setting = xml.replace(
        "<name>prefix</name>",
        "<name>prefix</name><nullif> </nullif>",
    );
    let bad = HopFile::parse(null_setting.as_bytes()).unwrap();
    assert!(import::convert(&bad, &Project::find(&dir), &dir, &[]).is_err());
    let length = xml.replace(
        "<name>prefix</name>",
        "<name>prefix</name><length>4</length>",
    );
    let bad = HopFile::parse(length.as_bytes()).unwrap();
    assert!(import::convert(&bad, &Project::find(&dir), &dir, &[]).is_err());
    let invalid = xml.replace("(a)(.*)", "(?&lt;=a)b");
    let bad = HopFile::parse(invalid.as_bytes()).unwrap();
    assert!(import::convert(&bad, &Project::find(&dir), &dir, &[]).is_err());
    std::fs::remove_dir_all(dir).unwrap();
}
