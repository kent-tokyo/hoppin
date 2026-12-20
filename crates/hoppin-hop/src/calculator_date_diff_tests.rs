//! Hop Calculator duration imports preserve time and signed truncation.
use crate::{HopFile, Project, import};
use hoppin_core::data::Value;
use hoppin_engine::runner::{self, Capture, RunOptions};
use std::sync::Arc;

#[test]
fn calculator_date_diffs_use_wall_clock_duration_in_all_units() {
    let dir = std::env::temp_dir().join(format!("hoppin-hop-date-diff-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut calculations = String::new();
    for (name, ty) in [
        ("days", "DATE_DIFF"),
        ("hours", "DATE_DIFF_HR"),
        ("minutes", "DATE_DIFF_MN"),
        ("seconds", "DATE_DIFF_SEC"),
        ("milliseconds", "DATE_DIFF_MSEC"),
    ] {
        calculations.push_str(&format!("<calculation><field_name>{name}</field_name><calc_type>{ty}</calc_type><field_a>a</field_a><field_b>b</field_b><value_type>Integer</value_type></calculation>"));
    }
    let xml = format!(
        r#"<pipeline><info><name>duration</name></info><order><hop><from>input</from><to>calc</to><enabled>Y</enabled></hop><hop><from>calc</from><to>output</to><enabled>Y</enabled></hop></order>
    <transform><name>input</name><type>DataGrid</type><fields><field><name>a</name><type>String</type></field><field><name>b</name><type>String</type></field></fields><data>
    <line><item>2026-01-02 00:00:00.900</item><item>2026-01-01 23:59:59.400</item></line>
    <line><item>2026-01-01 23:59:59.400</item><item>2026-01-02 00:00:00.900</item></line>
    </data></transform><transform><name>calc</name><type>Calculator</type>{calculations}</transform>
    <transform><name>output</name><type>TextFileOutput</type><separator>,</separator><header>Y</header><file><name>result</name><extention>csv</extention></file></transform></pipeline>"#
    );
    let file = HopFile::parse(xml.as_bytes()).unwrap();
    let converted = import::convert(&file, &Project::find(&dir), &dir, &[]).unwrap();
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
    for (index, seconds, milliseconds) in [(0, 1, 1500), (1, -1, -1500)] {
        for name in ["days", "hours", "minutes"] {
            assert_eq!(rows[index][schema.index_of(name).unwrap()], Value::Int(0));
        }
        assert_eq!(
            rows[index][schema.index_of("seconds").unwrap()],
            Value::Int(seconds)
        );
        assert_eq!(
            rows[index][schema.index_of("milliseconds").unwrap()],
            Value::Int(milliseconds)
        );
    }
    drop(rows);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
#[ignore = "requires HOPPIN_HOP_TRANSFORMS pointing to a writable copy of the pinned Hop transforms project"]
fn official_calculator_dates_golden() {
    let project = std::path::PathBuf::from(std::env::var_os("HOPPIN_HOP_TRANSFORMS").unwrap());
    let source = project.join("0011-calculator-dates.hpl");
    let test_path = project.join("metadata/unit-test/0011-calculator-dates UNIT.json");
    let imported_test = crate::import_test::import_test(&test_path).unwrap();
    let imported = import::import(&source, &[]).unwrap();
    std::fs::write(
        crate::import_wf::imported_name(&source.to_string_lossy()),
        imported.definition.to_toml(),
    )
    .unwrap();
    let params = vec![(
        "PROJECT_HOME".into(),
        project.to_string_lossy().into_owned(),
    )];
    let failures =
        hoppin_engine::unit_test::run(&imported_test.test, &test_path, &params, &[]).unwrap();
    assert!(failures.is_empty(), "{failures:#?}");
}
