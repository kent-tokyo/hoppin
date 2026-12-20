use crate::{HopFile, Project, import};
use hoppin_core::data::Value;
use hoppin_engine::runner::{self, Capture, RunOptions};
use std::sync::Arc;

#[test]
fn group_by_uses_literal_star_and_backtick_names() {
    let dir = std::env::temp_dir().join(format!("hoppin-group-column-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let xml = r#"<pipeline><info><name>finance</name></info>
    <order><hop><from>input</from><to>group</to><enabled>Y</enabled></hop><hop><from>group</from><to>output</to><enabled>Y</enabled></hop></order>
    <transform><name>input</name><type>DataGrid</type><fields><field><name>entity</name><type>String</type></field><field><name>*</name><type>String</type></field><field><name>`売上`</name><type>Integer</type></field></fields><data><line><item>A</item><item>X</item><item>10</item></line><line><item>A</item><item/><item>20</item></line></data></transform>
    <transform><name>group</name><type>GroupBy</type><group><field><name>entity</name></field></group><fields><field><aggregate>counted</aggregate><subject>*</subject><type>COUNT_ALL</type></field><field><aggregate>total</aggregate><subject>`売上`</subject><type>SUM</type></field></fields></transform>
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
        vec![vec![Value::Text("A".into()), Value::Int(1), Value::Int(30)]]
    );
    std::fs::remove_dir_all(dir).unwrap();
}
