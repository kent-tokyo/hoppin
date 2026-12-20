use crate::{HopFile, Project, import};
use hoppin_core::data::Value;
use hoppin_engine::runner::{self, Capture, RunOptions};
use std::sync::Arc;

#[test]
fn hop_import_splits_delimiters_inside_enclosures_correctly() {
    let dir = std::env::temp_dir().join(format!("hoppin-field-enclosure-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let xml = r#"<pipeline><info><name>finance</name></info>
    <order><hop><from>input</from><to>split</to><enabled>Y</enabled></hop><hop><from>split</from><to>output</to><enabled>Y</enabled></hop></order>
    <transform><name>input</name><type>DataGrid</type><fields><field><name>source</name><type>String</type></field><field><name>tail</name><type>String</type></field></fields><data><line><item>ACME,&quot;Tokyo, Japan&quot;,JPY</item><item>keep</item></line></data></transform>
    <transform><name>split</name><type>FieldSplitter</type><splitfield>source</splitfield><delimiter>,</delimiter><enclosure>&quot;</enclosure><keep_split_field>Y</keep_split_field><fields><field><name>company</name><type>String</type></field><field><name>location</name><type>String</type></field><field><name>currency</name><type>String</type></field></fields></transform>
    <transform><name>output</name><type>TextFileOutput</type><separator>,</separator><header>Y</header><file><name>result</name><extention>csv</extention></file></transform></pipeline>"#;
    let file = HopFile::parse(xml.as_bytes()).unwrap();
    let imported = import::convert(&file, &Project::find(&dir), &dir, &[]).unwrap();
    assert!(
        imported
            .notes
            .iter()
            .any(|n| n.contains("HOP_SPLIT_FIELDS_REMOVE_ENCLOSURE"))
    );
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
    assert_eq!(
        schema.names().collect::<Vec<_>>(),
        ["source", "tail", "company", "location", "currency"]
    );
    let rows = capture.rows.lock().unwrap();
    assert_eq!(
        rows[0][2..],
        [
            Value::Text("ACME".into()),
            Value::Text("\"Tokyo, Japan\"".into()),
            Value::Text("JPY".into())
        ]
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
#[ignore = "requires HOPPIN_HOP_TRANSFORMS pointing to the pinned Hop transforms project"]
fn official_enclosure_example_configuration() {
    use hoppin_core::data::{DataType, Field, Row, Schema};
    use hoppin_engine::definition::StepKind;
    use hoppin_engine::transform::{Outcome, Transform};
    let root = std::path::PathBuf::from(std::env::var_os("HOPPIN_HOP_TRANSFORMS").unwrap());
    let file = HopFile::read(&root.join("0003-field-splitter-enclosure.hpl")).unwrap();
    let transform = file
        .steps
        .iter()
        .find(|s| s.name == "Split fields")
        .unwrap();
    let steps = super::field_splitter(transform, &mut Vec::new()).unwrap();
    let StepKind::HopFieldSplit {
        column,
        separator,
        enclosure,
        into,
        keep,
        ..
    } = &steps[0].kind
    else {
        panic!("expected enclosed split")
    };
    let mut step = hoppin_engine::hop_field_split::HopFieldSplit::new(
        column.clone(),
        separator.clone(),
        enclosure.clone(),
        into.clone(),
        *keep,
    );
    step.output_schema(&Schema::new(vec![Field::new("string", DataType::String)]))
        .unwrap();
    let Outcome::Keep(result) = step
        .apply(Row {
            row: 1,
            values: vec![Value::Text(
                "cpe:2.3:a:lemonldap-ng:\"lemonldap::\":2.0.3:*:*:*:*:*:*:*".into(),
            )],
        })
        .unwrap()
    else {
        panic!()
    };
    assert_eq!(
        result.values,
        ["cpe", "2.3", "a", "lemonldap-ng", "\"lemonldap::\""].map(|v| Value::Text(v.into()))
    );
}

#[test]
fn unsupported_enclosure_combinations_are_reported() {
    let xml = |extra: &str, field: &str| {
        format!(
            r#"<pipeline><info><name>x</name></info><transform><name>split</name><type>FieldSplitter</type><splitfield>source</splitfield><delimiter>,</delimiter><enclosure>&quot;</enclosure>{extra}<fields><field><name>out</name>{field}</field></fields></transform></pipeline>"#
        )
    };
    for (extra, field, expected) in [
        (
            "<escape_string>\\</escape_string>",
            "",
            "enclosure and escape",
        ),
        ("", "<id>x</id>", "field IDs"),
        ("", "<type>Integer</type>", "non-string"),
        ("", "<trimtype>both</trimtype>", "trimming"),
    ] {
        let file = HopFile::parse(xml(extra, field).as_bytes()).unwrap();
        let err = super::field_splitter(&file.steps[0], &mut Vec::new()).unwrap_err();
        assert!(err.contains(expected), "{err}");
    }
}
