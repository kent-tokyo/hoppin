//! Import of Hop Validator's literal forbidden prefixes and suffixes.
use crate::{HopFile, Project, import};
use hoppin_core::data::{DataType, Field, Row, Schema, Value};
use hoppin_engine::{
    definition::StepKind,
    transform::{Outcome, Transform},
    validate::Validate,
};

#[test]
fn imports_literal_forbidden_boundaries_with_other_rules() {
    let xml = r#"<pipeline><info><name>checks</name></info><order>
    <hop><from>input</from><to>validate</to><enabled>Y</enabled></hop><hop><from>validate</from><to>output</to><enabled>Y</enabled></hop></order>
    <transform><name>input</name><type>DataGrid</type><fields><field><name>code</name><type>String</type></field></fields><data><line><item>ok</item></line></data></transform>
    <transform><name>validate</name><type>Validator</type><validator_field><name>code</name><validation_name>entity code</validation_name><null_allowed>Y</null_allowed><start_string_not_allowed> 仮.</start_string_not_allowed><end_string_not_allowed>[x]</end_string_not_allowed><regular_expression>.*</regular_expression></validator_field></transform>
    <transform><name>output</name><type>Dummy</type></transform></pipeline>"#;
    let dir = std::env::temp_dir();
    let result = import::convert(
        &HopFile::parse(xml.as_bytes()).unwrap(),
        &Project::find(&dir),
        &dir,
        &[],
    )
    .unwrap();
    let toml = result.definition.to_toml();
    assert!(toml.contains("not-starts-with = \" 仮.\""), "{toml}");
    assert!(toml.contains("not-ends-with = \"[x]\""), "{toml}");
    let parsed = hoppin_engine::definition::parse(&toml).unwrap();
    let StepKind::Validate { rules, all } = &parsed
        .steps
        .iter()
        .find(|s| s.name == "validate")
        .unwrap()
        .kind
    else {
        panic!("expected validate")
    };
    let mut transform = Validate::new(rules.clone(), *all);
    transform
        .output_schema(&Schema::new(vec![Field::new("code", DataType::String)]))
        .unwrap();
    for (value, rejected) in [
        (" 仮.123", true),
        ("費用[x]", true),
        ("仮.123", false),
        ("費用x", false),
    ] {
        let result = transform
            .apply(Row {
                row: 1,
                values: vec![Value::Text(value.into())],
            })
            .unwrap();
        assert_eq!(
            matches!(result, Outcome::Reject { .. }),
            rejected,
            "{value}"
        );
    }
}

#[test]
fn a_forbidden_regular_expression_becomes_not_pattern() {
    let xml = r#"<pipeline><info><name>p</name></info><order><hop><from>grid</from><to>check</to><enabled>Y</enabled></hop></order><transform><name>grid</name><type>DataGrid</type><fields><field><name>code</name><type>String</type></field></fields><data><line><item>abc</item></line></data></transform><transform><name>check</name><type>Validator</type><validator_field><name>code</name><validation_name>no letters</validation_name><null_allowed>Y</null_allowed><only_null_allowed>N</only_null_allowed><only_numeric_allowed>N</only_numeric_allowed><regular_expression_not_allowed>[a-z]+</regular_expression_not_allowed></validator_field></transform></pipeline>"#;
    let dir = std::env::temp_dir();
    let file = HopFile::parse(xml.as_bytes()).unwrap();
    let result = import::convert(&file, &Project::find(&dir), &dir, &[]).unwrap();
    let toml = result.definition.to_toml();
    assert!(toml.contains("not-pattern = \"[a-z]+\""), "{toml}");
}
