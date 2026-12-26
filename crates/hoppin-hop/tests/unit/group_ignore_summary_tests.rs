use crate::{HopFile, Project, import};
use hoppin_core::data::Value;
use hoppin_engine::runner::{self, Capture, RunOptions};
use std::sync::Arc;

#[test]
fn imported_summary_retains_groups_with_all_rows_excluded() {
    let dir = std::env::temp_dir().join(format!("hoppin-group-summary-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let xml = r#"<pipeline><info><name>finance</name></info><order><hop><from>input</from><to>group</to><enabled>Y</enabled></hop><hop><from>group</from><to>output</to><enabled>Y</enabled></hop></order>
    <transform><name>input</name><type>DataGrid</type><fields><field><name>entity</name><type>String</type></field><field><name>amount</name><type>Integer</type></field><field><name>skip</name><type>Boolean</type></field></fields><data><line><item>A</item><item>100</item><item>Y</item></line><line><item>B</item><item>10</item><item>N</item></line><line><item>B</item><item>20</item><item>Y</item></line></data></transform>
    <transform><name>group</name><type>GroupBy</type><all_rows>N</all_rows><ignore_aggregate>Y</ignore_aggregate><field_ignore>skip</field_ignore><group><field><name>entity</name></field></group><fields><field><aggregate>total</aggregate><subject>amount</subject><type>SUM</type></field><field><aggregate>n</aggregate><type>COUNT_ANY</type></field></fields></transform>
    <transform><name>output</name><type>TextFileOutput</type><separator>,</separator><header>Y</header><file><name>out</name><extention>csv</extention></file></transform></pipeline>"#;
    let imported = import::convert(
        &HopFile::parse(xml.as_bytes()).unwrap(),
        &Project::find(&dir),
        &dir,
        &[],
    )
    .unwrap();
    let toml = imported.definition.to_toml();
    assert!(toml.contains("ignore-field = \"skip\""), "{toml}");
    let definition = hoppin_engine::definition::parse(&toml).unwrap();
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
    for (i, entity, total, n) in [(0, "A", Value::Null, 0), (1, "B", Value::Int(10), 1)] {
        assert_eq!(
            rows[i][schema.index_of("entity").unwrap()],
            Value::Text(entity.into())
        );
        assert_eq!(rows[i][schema.index_of("total").unwrap()], total);
        assert_eq!(rows[i][schema.index_of("n").unwrap()], Value::Int(n));
    }
    drop(rows);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
#[ignore = "requires HOPPIN_HOP_TRANSFORMS pointing to a writable copy of the pinned Hop transforms project"]
fn official_group_ignore_golden() {
    let project = std::path::PathBuf::from(std::env::var_os("HOPPIN_HOP_TRANSFORMS").unwrap());
    let source = project.join("0006-groupby-ignore-aggregate.hpl");
    let test_path = project.join("metadata/unit-test/0006-groupby-ignore-aggregate UNIT.json");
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
