use crate::{HopFile, Project, import};
use hoppin_core::data::Value;
use hoppin_engine::runner::{self, Capture, RunOptions};
use std::sync::Arc;

#[test]
fn group_by_preserves_concatenation_separator() {
    let dir = std::env::temp_dir().join(format!("hoppin-group-separator-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for (separator, expected) in [(" ", "東京 大阪"), (" / ", "東京 / 大阪")] {
        let xml = format!(
            r#"<pipeline><info><name>finance</name></info>
        <order><hop><from>input</from><to>group</to><enabled>Y</enabled></hop><hop><from>group</from><to>output</to><enabled>Y</enabled></hop></order>
        <transform><name>input</name><type>DataGrid</type><fields><field><name>entity</name><type>String</type></field><field><name>city</name><type>String</type></field></fields><data><line><item>A</item><item>東京</item></line><line><item>A</item><item>大阪</item></line></data></transform>
        <transform><name>group</name><type>GroupBy</type><group><field><name>entity</name></field></group><fields><field><aggregate>cities</aggregate><subject>city</subject><type>CONCAT_STRING</type><valuefield>{separator}</valuefield></field></fields></transform>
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
            vec![vec![Value::Text("A".into()), Value::Text(expected.into())]]
        );
    }
    std::fs::remove_dir_all(dir).unwrap();
}
