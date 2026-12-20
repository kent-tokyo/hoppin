//! Import and execute Field Splitter with enclosure and escape both set.
use crate::{HopFile, Project, import};
use hoppin_core::data::Value;
use hoppin_engine::runner::{self, Capture, RunOptions};
use std::sync::Arc;

#[test]
fn combined_enclosure_and_escape_survive_import_and_toml_round_trip() {
    let dir = std::env::temp_dir().join(format!("hoppin-field-combined-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for keep in ["Y", "N"] {
        let xml = format!(
            r#"<pipeline><info><name>finance</name></info>
        <order><hop><from>input</from><to>split</to><enabled>Y</enabled></hop><hop><from>split</from><to>output</to><enabled>Y</enabled></hop></order>
        <transform><name>input</name><type>DataGrid</type><fields><field><name>source</name><type>String</type></field><field><name>tail</name><type>String</type></field></fields><data><line><item>"AB"\,"CD",JPY</item><item>keep</item></line></data></transform>
        <transform><name>split</name><type>FieldSplitter</type><splitfield>source</splitfield><delimiter>,</delimiter><enclosure>&quot;</enclosure><escape_string>\</escape_string><keep_split_field>{keep}</keep_split_field><fields><field><name>company</name><type>String</type></field><field><name>currency</name><type>String</type></field></fields></transform>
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
        let schema = capture.schema.lock().unwrap().clone().unwrap();
        let rows = capture.rows.lock().unwrap();
        assert_eq!(
            rows[0][schema.index_of("company").unwrap()],
            Value::Text("\"AB\",\"CD\"".into())
        );
        assert_eq!(
            rows[0][schema.index_of("currency").unwrap()],
            Value::Text("JPY".into())
        );
        assert_eq!(schema.index_of("source").is_some(), keep == "Y");
    }
    std::fs::remove_dir_all(dir).unwrap();
}
