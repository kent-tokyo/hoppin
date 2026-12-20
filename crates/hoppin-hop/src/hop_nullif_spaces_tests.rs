use crate::{HopFile, Project, import};
use hoppin_core::data::Value;
use hoppin_engine::runner::{self, Capture, RunOptions};
use std::sync::Arc;

#[test]
fn null_if_distinguishes_padded_codes() {
    let dir = std::env::temp_dir().join(format!("hoppin-nullif-spaces-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let xml = r#"<pipeline><info><name>finance</name></info>
    <order><hop><from>input</from><to>nullif</to><enabled>Y</enabled></hop><hop><from>nullif</from><to>output</to><enabled>Y</enabled></hop></order>
    <transform><name>input</name><type>DataGrid</type><fields><field><name>code</name><type>String</type></field></fields><data><line><item> N/A </item></line><line><item>N/A</item></line></data></transform>
    <transform><name>nullif</name><type>NullIf</type><fields><field><name>code</name><value> N/A </value></field></fields></transform>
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
    assert_eq!(
        *capture.rows.lock().unwrap(),
        vec![vec![Value::Null], vec![Value::Text("N/A".into())]]
    );
    std::fs::remove_dir_all(dir).unwrap();
}
