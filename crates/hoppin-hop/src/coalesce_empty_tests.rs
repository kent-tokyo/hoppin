//! Verify Hop Coalesce empty-string behavior through import and execution.
use crate::{HopFile, Project, import};
use hoppin_core::data::{DataType, Field, Row, Schema, Value};
use hoppin_engine::{
    definition::StepKind,
    transform::{Calc, Outcome, Transform},
};

#[test]
fn coalesce_preserves_empty_string_setting_for_text_and_numeric_fields() {
    for enabled in [false, true] {
        let xml = format!(
            r#"<pipeline><info><name>coalesce</name></info><order>
        <hop><from>input</from><to>combine</to><enabled>Y</enabled></hop>
        <hop><from>combine</from><to>output</to><enabled>Y</enabled></hop></order>
        <transform><name>input</name><type>DataGrid</type><fields>
        <field><name>a</name><type>String</type></field><field><name>b</name><type>String</type></field><field><name>amount</name><type>Integer</type></field>
        </fields><data><line><item>x</item><item>y</item><item>1</item></line></data></transform>
        <transform><name>combine</name><type>Coalesce</type><empty_is_null>{}</empty_is_null><fields>
        <field><name>merged</name><input>a,b</input><remove>N</remove><type>None</type></field>
        <field><name>amount_copy</name><input>amount</input><remove>N</remove><type>None</type></field>
        </fields></transform><transform><name>output</name><type>Dummy</type></transform></pipeline>"#,
            if enabled { "Y" } else { "N" }
        );
        let dir = std::env::temp_dir();
        let result = import::convert(
            &HopFile::parse(xml.as_bytes()).unwrap(),
            &Project::find(&dir),
            &dir,
            &[],
        )
        .unwrap();
        let toml = result.definition.to_toml();
        assert_eq!(toml.contains("hop_empty_to_null"), enabled);
        let parsed = hoppin_engine::definition::parse(&toml).unwrap();
        let step = parsed.steps.iter().find(|s| s.name == "combine").unwrap();
        let StepKind::Calc { columns } = &step.kind else {
            panic!("expected calc")
        };
        let mut calc = Calc::new(columns.clone()).unwrap();
        let schema = Schema::new(vec![
            Field::new("a", DataType::String),
            Field::new("b", DataType::String),
            Field::new("amount", DataType::Integer),
        ]);
        let output_schema = calc.output_schema(&schema).unwrap();
        assert_eq!(output_schema.fields[4].ty, DataType::Integer);
        for (a, b, expected) in [
            (
                Value::Text("".into()),
                Value::Text("fallback".into()),
                if enabled {
                    Value::Text("fallback".into())
                } else {
                    Value::Text("".into())
                },
            ),
            (
                Value::Text(" ".into()),
                Value::Text("fallback".into()),
                Value::Text(" ".into()),
            ),
            (
                Value::Null,
                Value::Text("".into()),
                if enabled {
                    Value::Null
                } else {
                    Value::Text("".into())
                },
            ),
            (
                Value::Null,
                Value::Text("fallback".into()),
                Value::Text("fallback".into()),
            ),
        ] {
            let Outcome::Keep(row) = calc
                .apply(Row {
                    row: 1,
                    values: vec![a, b, Value::Int(42)],
                })
                .unwrap()
            else {
                panic!("unexpected rejection")
            };
            assert_eq!(row.values[3], expected);
            assert_eq!(row.values[4], Value::Int(42));
        }
    }
}

#[test]
#[ignore = "requires HOPPIN_HOP_TRANSFORMS pointing to a writable copy of the pinned Hop transforms project"]
fn official_coalesce_fields_golden() {
    let project = std::path::PathBuf::from(std::env::var_os("HOPPIN_HOP_TRANSFORMS").unwrap());
    let source = project.join("0016-coalesce-fields.hpl");
    let test_path = project.join("metadata/unit-test/0016-coalesce-fields UNIT.json");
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
