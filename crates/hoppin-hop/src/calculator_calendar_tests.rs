//! End-to-end Hop Calculator calendar conversion checks.
use crate::{HopFile, Project, import};
use hoppin_core::data::Value;
use hoppin_engine::runner::{self, Capture, RunOptions};
use std::sync::Arc;

#[test]
fn imported_calculator_keeps_iso_week_year_and_jde_dates() {
    let dir = std::env::temp_dir().join(format!("hoppin-hop-calendar-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let xml = r#"<pipeline><info><name>calendar</name></info>
    <order><hop><from>input</from><to>calc</to><enabled>Y</enabled></hop>
    <hop><from>calc</from><to>output</to><enabled>Y</enabled></hop></order>
    <transform><name>input</name><type>DataGrid</type><fields><field><name>day</name><type>String</type></field><field><name>jde</name><type>Integer</type></field></fields><data>
    <line><item>2021-01-03</item><item>100366</item></line><line><item>2019-12-30</item><item>109001</item></line></data></transform>
    <transform><name>calc</name><type>Calculator</type>
      <calculation><field_name>weekyear</field_name><calc_type>YEAR_OF_DATE_ISO8601</calc_type><field_a>day</field_a><value_type>Integer</value_type></calculation>
      <calculation><field_name>encoded</field_name><calc_type>DATE_TO_JDE_JULIAN</calc_type><field_a>day</field_a><value_type>Integer</value_type></calculation>
      <calculation><field_name>decoded</field_name><calc_type>JDE_JULIAN_TO_DATE</calc_type><field_a>jde</field_a><value_type>Date</value_type></calculation>
    </transform>
    <transform><name>output</name><type>TextFileOutput</type><separator>,</separator><header>Y</header><file><name>result</name><extention>csv</extention></file></transform></pipeline>"#;
    let file = HopFile::parse(xml.as_bytes()).unwrap();
    let converted = import::convert(&file, &Project::find(&dir), &dir, &[]).unwrap();
    assert!(
        converted
            .notes
            .iter()
            .any(|note| note.contains("whole-number"))
    );
    let definition = hoppin_engine::definition::parse(&converted.definition.to_toml()).unwrap();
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
    assert_eq!(rows.len(), 2);
    let get = |row: usize, name| rows[row][schema.index_of(name).unwrap()].clone();
    assert_eq!(get(0, "weekyear"), Value::Int(2020));
    assert_eq!(get(1, "weekyear"), Value::Int(2020));
    assert_eq!(get(0, "encoded"), Value::Int(121003));
    assert_eq!(get(1, "encoded"), Value::Int(119364));
    // A Date without a mask is written in Hop's default format.
    assert_eq!(
        get(0, "decoded"),
        Value::Text("2000/12/31 00:00:00.000".into())
    );
    assert_eq!(
        get(1, "decoded"),
        Value::Text("2009/01/01 00:00:00.000".into())
    );
    drop(rows);
    std::fs::remove_dir_all(dir).unwrap();
}
