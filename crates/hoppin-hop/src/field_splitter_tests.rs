//! Imported Hop Field Splitter preserves Hop's column order.
use crate::{HopFile, Project, import};
use hoppin_core::data::Value;
use hoppin_engine::runner::{self, Capture, RunOptions};
use std::sync::Arc;

#[test]
fn field_splitter_keeps_source_and_appends_fields_after_other_columns() {
    let dir = std::env::temp_dir().join(format!("hoppin-split-order-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for (keep, expected_names, expected_values) in [
        (
            "Y",
            vec!["source", "tail", "first", "second"],
            vec!["a,b", "untouched", "a", "b"],
        ),
        (
            "N",
            vec!["first", "second", "tail"],
            vec!["a", "b", "untouched"],
        ),
    ] {
        let xml = format!(
            r#"<pipeline><info><name>split</name></info>
        <order><hop><from>input</from><to>split</to><enabled>Y</enabled></hop><hop><from>split</from><to>output</to><enabled>Y</enabled></hop></order>
        <transform><name>input</name><type>DataGrid</type><fields><field><name>source</name><type>String</type></field><field><name>tail</name><type>String</type></field></fields><data><line><item>a,b</item><item>untouched</item></line></data></transform>
        <transform><name>split</name><type>FieldSplitter</type><splitfield>source</splitfield><delimiter>,</delimiter><keep_split_field>{keep}</keep_split_field><fields><field><name>first</name><type>String</type></field><field><name>second</name><type>String</type></field></fields></transform>
        <transform><name>output</name><type>TextFileOutput</type><separator>,</separator><header>Y</header><file><name>result</name><extention>csv</extention></file></transform></pipeline>"#
        );
        let file = HopFile::parse(xml.as_bytes()).unwrap();
        let result = import::convert(&file, &Project::find(&dir), &dir, &[]).unwrap();
        let serialized = result.definition.to_toml();
        let definition = hoppin_engine::definition::parse(&serialized).unwrap();
        assert_eq!(definition.to_toml(), serialized);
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
        assert_eq!(schema.names().collect::<Vec<_>>(), expected_names);
        let rows = capture.rows.lock().unwrap();
        assert_eq!(
            rows.as_slice(),
            &[expected_values
                .into_iter()
                .map(|s| Value::Text(s.into()))
                .collect::<Vec<_>>()]
        );
    }
    std::fs::remove_dir_all(dir).unwrap();
}
