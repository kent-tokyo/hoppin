//! End-to-end checks for locale-dependent Hop Calculator week numbering.
use crate::{HopFile, Project, import};
use hoppin_core::data::Value;
use hoppin_engine::runner::{self, Capture, RunOptions};
use std::sync::Arc;

#[test]
fn imported_week_number_accepts_explicit_hop_calendar_rules() {
    let dir = std::env::temp_dir().join(format!("hoppin-hop-week-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let xml = r#"<pipeline><info><name>week</name></info>
      <order><hop><from>input</from><to>calc</to><enabled>Y</enabled></hop><hop><from>calc</from><to>output</to><enabled>Y</enabled></hop></order>
      <transform><name>input</name><type>DataGrid</type><fields><field><name>day</name><type>String</type></field></fields>
      <data><line><item>2021-01-03</item></line></data></transform>
      <transform><name>calc</name><type>Calculator</type><calculation><field_name>week</field_name><calc_type>WEEK_OF_YEAR</calc_type><field_a>day</field_a><value_type>Integer</value_type><remove>N</remove></calculation></transform>
      <transform><name>output</name><type>TextFileOutput</type><separator>,</separator><header>Y</header><file><name>result</name><extention>csv</extention></file></transform></pipeline>"#;
    let hop = HopFile::parse(xml.as_bytes()).unwrap();
    let imported = import::convert(&hop, &Project::find(&dir), &dir, &[]).unwrap();
    assert!(imported.notes.iter().any(|n| n.contains("Java locale")));
    let toml = imported.definition.to_toml();
    let def = hoppin_engine::definition::parse(&toml).unwrap();
    assert_eq!(def.to_toml(), toml);
    for (params, expected) in [
        (vec![], 2),
        (
            vec![
                ("HOPPIN_HOP_WEEK_FIRST_DAY".into(), "1".into()),
                ("HOPPIN_HOP_WEEK_MIN_DAYS".into(), "4".into()),
            ],
            53,
        ),
    ] {
        let capture = Arc::new(Capture::new("output"));
        runner::run(
            &def,
            &RunOptions {
                base_dir: dir.clone(),
                params,
                capture: Some(capture.clone()),
                ..Default::default()
            },
        )
        .unwrap();
        let schema = capture.schema.lock().unwrap().clone().unwrap();
        assert_eq!(
            capture.rows.lock().unwrap()[0][schema.index_of("week").unwrap()],
            Value::Int(expected)
        );
    }
    std::fs::remove_dir_all(dir).unwrap();
}
