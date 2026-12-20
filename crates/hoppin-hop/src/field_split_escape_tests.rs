use crate::{HopFile, Project, import};
use hoppin_core::data::Value;
use hoppin_engine::runner::{self, Capture, RunOptions};
use std::sync::Arc;

#[test]
fn escaped_delimiter_survives_hop_import_and_toml_round_trip() {
    let dir = std::env::temp_dir().join(format!("hoppin-field-escape-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for keep in ["Y", "N"] {
        let xml = format!(
            r#"<pipeline><info><name>finance</name></info>
        <order><hop><from>input</from><to>split</to><enabled>Y</enabled></hop><hop><from>split</from><to>output</to><enabled>Y</enabled></hop></order>
        <transform><name>input</name><type>DataGrid</type><fields><field><name>source</name><type>String</type></field><field><name>tail</name><type>String</type></field></fields><data><line><item>ACME\, Japan,JPY</item><item>keep</item></line></data></transform>
        <transform><name>split</name><type>FieldSplitter</type><splitfield>source</splitfield><delimiter>,</delimiter><escape_string>\</escape_string><keep_split_field>{keep}</keep_split_field><fields><field><name>company</name><type>String</type></field><field><name>currency</name><type>String</type></field></fields></transform>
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
            Value::Text("ACME, Japan".into())
        );
        assert_eq!(
            rows[0][schema.index_of("currency").unwrap()],
            Value::Text("JPY".into())
        );
        assert_eq!(schema.index_of("source").is_some(), keep == "Y");
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
#[ignore = "requires HOPPIN_HOP_TRANSFORMS pointing to the pinned Hop transforms project"]
fn official_escape_example_configuration() {
    use hoppin_core::data::{DataType, Field, Row, Schema};
    use hoppin_engine::definition::StepKind;
    use hoppin_engine::transform::{Outcome, Transform};
    let root = std::path::PathBuf::from(std::env::var_os("HOPPIN_HOP_TRANSFORMS").unwrap());
    let file = HopFile::read(&root.join("0003-field-splitter-escape-string.hpl")).unwrap();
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
        escape,
        into,
        keep,
    } = &steps[0].kind
    else {
        panic!("expected escaped split")
    };
    let mut step = hoppin_engine::hop_field_split::HopFieldSplit::new(
        column.clone(),
        separator.clone(),
        enclosure.clone(),
        into.clone(),
        *keep,
    )
    .with_escape(escape.clone());
    step.output_schema(&Schema::new(vec![Field::new("string", DataType::String)]))
        .unwrap();
    let Outcome::Keep(result) = step
        .apply(Row {
            row: 1,
            values: vec![Value::Text(
                r"cpe:2.3:a:lemonldap-ng:lemonldap\\:\\::2.0.3:*:*:*:*:*:*:*".into(),
            )],
        })
        .unwrap()
    else {
        panic!()
    };
    assert_eq!(
        result.values,
        ["cpe", "2.3", "a", "lemonldap-ng", "lemonldap::"].map(|v| Value::Text(v.into()))
    );
}

#[test]
fn escape_with_field_ids_or_conversion_is_rejected() {
    let xml = |field: &str| {
        format!(
            r#"<pipeline><info><name>x</name></info><transform><name>split</name><type>FieldSplitter</type><splitfield>source</splitfield><delimiter>,</delimiter><escape_string>\</escape_string><fields><field><name>out</name>{field}</field></fields></transform></pipeline>"#
        )
    };
    for (field, expected) in [
        ("<id>k</id>", "field IDs"),
        ("<type>Integer</type>", "non-string"),
        ("<trimtype>both</trimtype>", "trimming"),
    ] {
        let file = HopFile::parse(xml(field).as_bytes()).unwrap();
        let err = super::field_splitter(&file.steps[0], &mut Vec::new()).unwrap_err();
        assert!(err.contains(expected), "{err}");
    }
}
