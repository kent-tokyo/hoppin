//! Hop Validator's only-null restriction survives import and TOML round-tripping.
use crate::{HopFile, Project, import};
use hoppin_core::data::{DataType, Field, Row, Schema, Value};
use hoppin_engine::{
    definition::StepKind,
    transform::{Outcome, Transform},
    validate::Validate,
};

#[test]
fn imported_only_null_rule_rejects_populated_adjustments() {
    let xml = r#"<pipeline><info><name>checks</name></info><order>
    <hop><from>input</from><to>validate</to><enabled>Y</enabled></hop>
    <hop><from>validate</from><to>output</to><enabled>Y</enabled></hop></order>
    <transform><name>input</name><type>DataGrid</type><fields><field><name>reserved</name><type>String</type></field></fields><data><line><item>value</item></line></data></transform>
    <transform><name>validate</name><type>Validator</type><validator_field><name>reserved</name><validation_name>unused adjustment</validation_name><null_allowed>Y</null_allowed><only_null_allowed>Y</only_null_allowed></validator_field></transform>
    <transform><name>output</name><type>Dummy</type></transform></pipeline>"#;
    let dir = std::env::temp_dir();
    let file = HopFile::parse(xml.as_bytes()).unwrap();
    let result = import::convert(&file, &Project::find(&dir), &dir, &[]).unwrap();
    let toml = result.definition.to_toml();
    assert!(toml.contains("only-null = true"), "{toml}");
    let parsed = hoppin_engine::definition::parse(&toml).unwrap();
    let step = parsed.steps.iter().find(|s| s.name == "validate").unwrap();
    let StepKind::Validate { rules, all } = &step.kind else {
        panic!("expected validate")
    };
    let mut transform = Validate::new(rules.clone(), *all);
    transform
        .output_schema(&Schema::new(vec![Field::new("reserved", DataType::String)]))
        .unwrap();
    let row = |value| Row {
        row: 1,
        values: vec![value],
    };
    for value in [Value::Null, Value::Text("".into())] {
        assert!(matches!(
            transform.apply(row(value)).unwrap(),
            Outcome::Keep(_)
        ));
    }
    for value in [Value::Text(" ".into()), Value::Text("100".into())] {
        assert!(matches!(
            transform.apply(row(value)).unwrap(),
            Outcome::Reject { .. }
        ));
    }
}
