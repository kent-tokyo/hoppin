//! End-to-end checks for Hop String Cut import and execution.
use crate::{HopFile, Project, import};
use hoppin_core::data::Value;
use hoppin_engine::runner::{self, Capture, RunOptions};
use std::sync::Arc;

#[test]
fn imported_string_cut_runs_with_hop_index_rules() {
    let dir = std::env::temp_dir().join(format!("hoppin-cut-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let cases = [
        (2, 5, Some("大阪京")),
        (0, 0, Some("東京大阪京都")),
        (2, 0, None),
        (0, -3, Some("阪京都")),
        (-1, -3, Some("阪京")),
        (-3, -1, None),
    ];
    for (from, to, expected) in cases {
        let xml = format!(
            r#"<pipeline><info><name>cut</name></info>
          <order><hop><from>input</from><to>cut</to><enabled>Y</enabled></hop>
          <hop><from>cut</from><to>output</to><enabled>Y</enabled></hop></order>
          <transform><name>input</name><type>DataGrid</type><fields><field><name>x</name><type>String</type></field></fields><data><line><item>東京大阪京都</item></line></data></transform>
          <transform><name>cut</name><type>StringCut</type><fields><field><in_stream_name>x</in_stream_name><out_stream_name>result</out_stream_name><cut_from>{from}</cut_from><cut_to>{to}</cut_to></field></fields></transform>
          <transform><name>output</name><type>TextFileOutput</type><separator>,</separator><header>Y</header><file><name>result</name><extention>csv</extention></file><fields><field><name>x</name></field><field><name>result</name></field></fields></transform></pipeline>"#
        );
        let file = HopFile::parse(xml.as_bytes()).unwrap();
        let result = import::convert(&file, &Project::find(&dir), &dir, &[]).unwrap();
        let definition = hoppin_engine::definition::parse(&result.definition.to_toml()).unwrap();
        let capture = Arc::new(Capture::new("output"));
        let options = RunOptions {
            base_dir: dir.clone(),
            capture: Some(capture.clone()),
            ..Default::default()
        };
        runner::run(&definition, &options).unwrap();
        let schema = capture.schema.lock().unwrap().clone().unwrap();
        let rows = capture.rows.lock().unwrap();
        assert_eq!(rows.len(), 1);
        let column = schema.index_of("result").unwrap();
        assert_eq!(
            rows[0][column],
            expected.map_or(Value::Null, |v| Value::Text(v.into())),
            "{from}, {to}"
        );
        if from != 0 || to != 0 {
            assert!(result.notes.iter().any(|note| note.contains("surrogate")));
        }
    }
    std::fs::remove_dir_all(dir).unwrap();
}
