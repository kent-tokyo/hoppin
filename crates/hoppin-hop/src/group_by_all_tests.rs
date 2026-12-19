//! End-to-end Hop import, serialization and execution for all-row grouping.
use crate::{HopFile, Project, import};
use hoppin_core::data::Value;
use hoppin_engine::runner::{self, Capture, RunOptions};
use std::sync::Arc;

#[test]
fn imported_all_rows_preserves_details_and_numbers() {
    let dir = std::env::temp_dir().join(format!("hoppin-group-all-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let xml = r#"<pipeline><info><name>finance</name></info>
      <order><hop><from>input</from><to>group</to><enabled>Y</enabled></hop><hop><from>group</from><to>output</to><enabled>Y</enabled></hop></order>
      <transform><name>input</name><type>DataGrid</type><fields><field><name>entity</name><type>String</type></field><field><name>amount</name><type>Integer</type></field></fields><data><line><item>A</item><item>10</item></line><line><item>A</item><item>20</item></line><line><item>B</item><item>5</item></line><line><item>A</item><item>1</item></line></data></transform>
      <transform><name>group</name><type>GroupBy</type><all_rows>Y</all_rows><add_linenr>Y</add_linenr><linenr_fieldname>line</linenr_fieldname><group><field><name>entity</name></field></group><fields><field><aggregate>total</aggregate><subject>amount</subject><type>SUM</type></field></fields></transform>
      <transform><name>output</name><type>TextFileOutput</type><separator>,</separator><header>Y</header><file><name>result</name><extention>csv</extention></file></transform></pipeline>"#;
    let file = HopFile::parse(xml.as_bytes()).unwrap();
    let result = import::convert(&file, &Project::find(&dir), &dir, &[]).unwrap();
    let definition = hoppin_engine::definition::parse(&result.definition.to_toml()).unwrap();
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
    let vals = rows
        .iter()
        .map(|row| {
            (
                row[schema.index_of("entity").unwrap()].to_string(),
                row[schema.index_of("total").unwrap()].to_string(),
                row[schema.index_of("line").unwrap()].clone(),
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(
        vals,
        [
            ("A".into(), "30".into(), Value::Int(1)),
            ("A".into(), "30".into(), Value::Int(2)),
            ("B".into(), "5".into(), Value::Int(1)),
            ("A".into(), "1".into(), Value::Int(1))
        ]
    );
    std::fs::remove_dir_all(dir).unwrap();
}
