use crate::{HopFile, Project, import};
use hoppin_core::data::Value;
use hoppin_engine::runner::{self, Capture, RunOptions};
use std::sync::Arc;

#[test]
fn imported_group_by_all_retains_excluded_financial_rows() {
    let dir = std::env::temp_dir().join(format!("hoppin-group-ignore-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let xml = r#"<pipeline><info><name>finance</name></info><order><hop><from>input</from><to>group</to><enabled>Y</enabled></hop><hop><from>group</from><to>output</to><enabled>Y</enabled></hop></order>
    <transform><name>input</name><type>DataGrid</type><fields><field><name>entity</name><type>String</type></field><field><name>amount</name><type>Integer</type></field><field><name>skip</name><type>Boolean</type></field></fields><data><line><item>A</item><item>100</item><item>Y</item></line><line><item>A</item><item>10</item><item>N</item></line><line><item>B</item><item>5</item><item>Y</item></line></data></transform>
    <transform><name>group</name><type>GroupBy</type><all_rows>Y</all_rows><ignore_aggregate>Y</ignore_aggregate><field_ignore>skip</field_ignore><add_linenr>Y</add_linenr><linenr_fieldname>line</linenr_fieldname><group><field><name>entity</name></field></group><fields><field><aggregate>total</aggregate><subject>amount</subject><type>SUM</type></field><field><aggregate>count</aggregate><type>COUNT_ANY</type></field></fields></transform>
    <transform><name>output</name><type>TextFileOutput</type><separator>,</separator><header>Y</header><file><name>result</name><extention>csv</extention></file></transform></pipeline>"#;
    let file = HopFile::parse(xml.as_bytes()).unwrap();
    let converted = import::convert(&file, &Project::find(&dir), &dir, &[]).unwrap();
    let toml = converted.definition.to_toml();
    assert!(toml.contains("ignore-field = \"skip\""), "{toml}");
    let def = hoppin_engine::definition::parse(&toml).unwrap();
    let capture = Arc::new(Capture::new("output"));
    runner::run(
        &def,
        &RunOptions {
            base_dir: dir.clone(),
            capture: Some(capture.clone()),
            ..Default::default()
        },
    )
    .unwrap();
    let rows = capture.rows.lock().unwrap();
    assert_eq!(
        *rows,
        vec![
            vec![
                Value::Text("A".into()),
                Value::Int(100),
                Value::Bool(true),
                Value::Int(10),
                Value::Int(1),
                Value::Int(1)
            ],
            vec![
                Value::Text("A".into()),
                Value::Int(10),
                Value::Bool(false),
                Value::Int(10),
                Value::Int(1),
                Value::Int(2)
            ],
            vec![
                Value::Text("B".into()),
                Value::Int(5),
                Value::Bool(true),
                Value::Null,
                Value::Int(0),
                Value::Int(1)
            ]
        ]
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn unsupported_aggregations_and_missing_ignore_field_are_reported() {
    let xml = |kind: &str, field: &str| {
        format!(
            r#"<pipeline><info><name>x</name></info><transform><name>group</name><type>GroupBy</type><all_rows>Y</all_rows><ignore_aggregate>Y</ignore_aggregate>{field}<fields><field><aggregate>x</aggregate><subject>amount</subject><type>{kind}</type></field></fields></transform></pipeline>"#
        )
    };
    let source =
        HopFile::parse(xml("COUNT_DISTINCT", "<field_ignore>skip</field_ignore>").as_bytes())
            .unwrap();
    assert!(
        super::group_by(
            &source.steps[0],
            &Default::default(),
            &Default::default(),
            &mut Vec::new()
        )
        .unwrap_err()
        .contains("not supported")
    );
    let missing = HopFile::parse(xml("SUM", "").as_bytes()).unwrap();
    assert!(
        super::group_by(
            &missing.steps[0],
            &Default::default(),
            &Default::default(),
            &mut Vec::new()
        )
        .unwrap_err()
        .contains("boolean field")
    );
}
