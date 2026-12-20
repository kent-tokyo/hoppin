use crate::{HopFile, Project, import};
use hoppin_core::data::Value;
use hoppin_engine::runner::{self, Capture, RunOptions};
use std::sync::Arc;

#[test]
fn generator_preserves_string_constants() {
    let dir = std::env::temp_dir().join(format!("hoppin-generator-text-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let xml = r#"<pipeline><info><name>finance</name></info>
    <order><hop><from>generate</from><to>output</to><enabled>Y</enabled></hop></order>
    <transform><name>generate</name><type>RowGenerator</type><limit>2</limit><fields>
      <field><name>entity</name><type>String</type><nullif> JP 01 </nullif></field>
      <field><name>space</name><type>String</type><nullif> </nullif></field>
      <field><name>amount</name><type>Integer</type><nullif> 42 </nullif></field>
      <field><name>empty</name><type>String</type><nullif>ignored</nullif><set_empty_string>Y</set_empty_string></field>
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
    let row = vec![
        Value::Text(" JP 01 ".into()),
        Value::Text(" ".into()),
        Value::Int(42),
        Value::Null,
    ];
    assert_eq!(*capture.rows.lock().unwrap(), vec![row.clone(), row]);
    std::fs::remove_dir_all(dir).unwrap();
}
