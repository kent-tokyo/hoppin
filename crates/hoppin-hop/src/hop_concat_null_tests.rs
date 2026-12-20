use crate::{HopFile, Project, import};
use hoppin_core::data::Value;
use hoppin_engine::runner::{self, Capture, RunOptions};
use std::sync::Arc;

#[test]
fn concat_fields_uses_each_null_placeholder() {
    let dir = std::env::temp_dir().join(format!("hoppin-concat-null-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for (forced, expected) in [("N", "A; 未入力 "), ("Y", "\"A\";\" 未入力 \"")] {
        let xml = format!(
            r#"<pipeline><info><name>finance</name></info>
        <order><hop><from>input</from><to>join</to><enabled>Y</enabled></hop><hop><from>join</from><to>output</to><enabled>Y</enabled></hop></order>
        <transform><name>input</name><type>DataGrid</type><fields><field><name>code</name><type>String</type></field><field><name>amount</name><type>Integer</type></field></fields><data><line><item>A</item><item/></line></data></transform>
        <transform><name>join</name><type>ConcatFields</type><ConcatFields><targetFieldName>line</targetFieldName><removeSelectedFields>N</removeSelectedFields></ConcatFields><separator>;</separator><enclosure>&quot;</enclosure><force_enclosure>{forced}</force_enclosure><fields><field><name>code</name></field><field><name>amount</name><nullif> 未入力 </nullif></field></fields></transform>
        <transform><name>output</name><type>TextFileOutput</type><separator>,</separator><header>Y</header><file><name>result</name><extention>csv</extention></file></transform></pipeline>"#
        );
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
                Value::Null,
                Value::Text(expected.into())
            ]]
        );
    }
    std::fs::remove_dir_all(dir).unwrap();
}
