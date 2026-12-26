use crate::{HopFile, Project, import};
use hoppin_core::data::Value;
use hoppin_engine::runner::{self, Capture, RunOptions};
use std::sync::Arc;

#[test]
fn analytic_query_accepts_comma_and_backtick_in_column() {
    let dir = std::env::temp_dir().join(format!("hoppin-analytic-column-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let xml = r#"<pipeline><info><name>finance</name></info>
    <order><hop><from>input</from><to>analytic</to><enabled>Y</enabled></hop><hop><from>analytic</from><to>output</to><enabled>Y</enabled></hop></order>
    <transform><name>input</name><type>DataGrid</type><fields><field><name>売上, `USD`</name><type>Integer</type></field></fields><data><line><item>10</item></line><line><item>20</item></line><line><item>30</item></line></data></transform>
    <transform><name>analytic</name><type>AnalyticQuery</type><group/><fields><field><aggregate>previous</aggregate><subject>売上, `USD`</subject><type>LAG</type><valuefield>1</valuefield></field><field><aggregate>future</aggregate><subject>売上, `USD`</subject><type>LEAD</type><valuefield>2</valuefield></field></fields></transform>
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
        vec![
            vec![Value::Int(10), Value::Null, Value::Int(30)],
            vec![Value::Int(20), Value::Int(10), Value::Null],
            vec![Value::Int(30), Value::Int(20), Value::Null]
        ]
    );
    std::fs::remove_dir_all(dir).unwrap();
}
