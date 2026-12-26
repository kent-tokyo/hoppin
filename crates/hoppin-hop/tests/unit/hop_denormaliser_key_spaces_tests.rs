use crate::{HopFile, Project, import};
use hoppin_core::data::Value;
use hoppin_engine::runner::{self, Capture, RunOptions};
use std::sync::Arc;

#[test]
fn denormaliser_preserves_spaces_in_finance_category_keys() {
    let dir =
        std::env::temp_dir().join(format!("hoppin-denormaliser-spaces-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let xml = r#"<pipeline><info><name>finance</name></info>
      <order><hop><from>input</from><to>pivot</to><enabled>Y</enabled></hop><hop><from>pivot</from><to>output</to><enabled>Y</enabled></hop></order>
      <transform><name>input</name><type>DataGrid</type><fields><field><name>entity</name><type>String</type></field><field><name>category</name><type>String</type></field><field><name>amount</name><type>Integer</type></field></fields><data><line><item>A</item><item> actual </item><item>10</item></line><line><item>A</item><item>actual</item><item>20</item></line></data></transform>
      <transform><name>pivot</name><type>Denormaliser</type><key_field>category</key_field><group><field><name>entity</name></field></group><fields>
        <field><field_name>amount</field_name><key_value> actual </key_value><target_name>padded</target_name><target_aggregation_type>SUM</target_aggregation_type></field>
        <field><field_name>amount</field_name><key_value>actual</key_value><target_name>plain</target_name><target_aggregation_type>SUM</target_aggregation_type></field>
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
    assert_eq!(
        *capture.rows.lock().unwrap(),
        vec![vec![
            Value::Text("A".into()),
            Value::Int(10),
            Value::Int(20)
        ]]
    );
    std::fs::remove_dir_all(dir).unwrap();
}
