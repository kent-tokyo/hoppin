use crate::{HopFile, Project, import};
use hoppin_core::data::Value;
use hoppin_engine::runner::{self, Capture, RunOptions};
use std::sync::Arc;

#[test]
fn imports_and_executes_group_by_newline_concat() {
    let dir = std::env::temp_dir().join(format!("hoppin-group-newline-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let xml = r#"<pipeline><info><name>finance</name></info>
      <order><hop><from>input</from><to>group</to><enabled>Y</enabled></hop><hop><from>group</from><to>output</to><enabled>Y</enabled></hop></order>
      <transform><name>input</name><type>DataGrid</type><fields><field><name>entity</name><type>String</type></field><field><name>note</name><type>String</type></field></fields><data><line><item>A</item><item>売上</item></line><line><item>A</item><item>利益</item></line></data></transform>
      <transform><name>group</name><type>GroupBy</type><group><field><name>entity</name></field></group><fields><field><aggregate>notes</aggregate><subject>note</subject><type>CONCAT_STRING_CRLF</type></field></fields></transform>
      <transform><name>output</name><type>TextFileOutput</type><separator>,</separator><header>Y</header><file><name>result</name><extention>csv</extention></file></transform></pipeline>"#;
    let file = HopFile::parse(xml.as_bytes()).unwrap();
    let imported = import::convert(&file, &Project::find(&dir), &dir, &[]).unwrap();
    assert!(
        imported
            .notes
            .iter()
            .any(|n| n.contains("import host") && n.contains("NULL"))
    );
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
    let newline = if cfg!(windows) { "\r\n" } else { "\n" };
    assert_eq!(
        *capture.rows.lock().unwrap(),
        vec![vec![
            Value::Text("A".into()),
            Value::Text(format!("売上{newline}利益"))
        ]]
    );
    std::fs::remove_dir_all(dir).unwrap();
}
