use crate::{HopFile, Project, import};
use hoppin_core::data::{DataType, Value};
use hoppin_engine::runner::{self, Capture, RunOptions};
use std::sync::Arc;

#[test]
fn imported_constants_keep_field_types_and_spaces() {
    let dir = std::env::temp_dir().join(format!("hoppin-set-constant-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let xml = r#"<pipeline><info><name>finance</name></info>
      <order><hop><from>input</from><to>set</to><enabled>Y</enabled></hop><hop><from>set</from><to>output</to><enabled>Y</enabled></hop></order>
      <transform><name>input</name><type>DataGrid</type><fields><field><name>entity</name><type>String</type></field><field><name>amount</name><type>Integer</type></field><field><name>literal</name><type>String</type></field></fields><data><line><item>old</item><item>10</item><item>old</item></line></data></transform>
      <transform><name>set</name><type>SetValueConstant</type><usevar>N</usevar><fields>
        <field><name>entity</name><value> JP </value></field><field><name>amount</name><value>9007199254740993</value></field><field><name>literal</name><value>${ENTITY}</value></field>
      </fields></transform>
      <transform><name>output</name><type>TextFileOutput</type><separator>,</separator><header>Y</header><file><name>result</name><extention>csv</extention></file></transform></pipeline>"#;
    for (usevar, expected) in [("N", "${ENTITY}"), ("Y", "changed")] {
        let xml = xml.replace("<usevar>N</usevar>", &format!("<usevar>{usevar}</usevar>"));
        let file = HopFile::parse(xml.as_bytes()).unwrap();
        let imported = import::convert(&file, &Project::find(&dir), &dir, &[]).unwrap();
        let mut definition =
            hoppin_engine::definition::parse(&imported.definition.to_toml()).unwrap();
        definition
            .parameters
            .push(("ENTITY".into(), "default".into()));
        let capture = Arc::new(Capture::new("output"));
        runner::run(
            &definition,
            &RunOptions {
                base_dir: dir.clone(),
                capture: Some(capture.clone()),
                params: vec![("ENTITY".into(), "changed".into())],
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(
            capture.schema.lock().unwrap().as_ref().unwrap().fields[1].ty,
            DataType::Integer
        );
        assert_eq!(
            *capture.rows.lock().unwrap(),
            vec![vec![
                Value::Text(" JP ".into()),
                Value::Int(9007199254740993),
                Value::Text(expected.into())
            ]]
        );
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn rejects_masks_and_duplicate_fields() {
    for (fields, expected) in [
        (
            "<field><name>amount</name><value>1,00</value><mask>0,00</mask></field>",
            "conversion masks",
        ),
        (
            "<field><name>amount</name><value>1</value></field><field><name>AMOUNT</name><value>2</value></field>",
            "more than once",
        ),
    ] {
        let xml = format!(
            r#"<pipeline><info><name>finance</name></info><transform><name>set</name><type>SetValueConstant</type><fields>{fields}</fields></transform></pipeline>"#
        );
        let file = HopFile::parse(xml.as_bytes()).unwrap();
        let err = crate::set_value_constant::import(&file.steps[0], &mut Vec::new()).unwrap_err();
        assert!(err.contains(expected), "{err}");
    }
}

#[test]
fn empty_constant_fields_fail_on_first_row_but_allow_an_empty_stream() {
    let xml = r#"<pipeline><info><name>empty</name></info><transform><name>set</name><type>SetValueConstant</type><fields/></transform></pipeline>"#;
    let file = HopFile::parse(xml.as_bytes()).unwrap();
    let mut notes = Vec::new();
    let steps = crate::set_value_constant::import(&file.steps[0], &mut notes).unwrap();
    assert_eq!(steps.len(), 1);
    assert!(matches!(
        steps[0].kind,
        hoppin_engine::definition::StepKind::Abort { threshold: 0, .. }
    ));
    assert!(notes.iter().any(|n| n.contains("metadata injection")));
    // The engine's abort step is tested independently for its zero-row and
    // first-row behavior; this checks that import chooses that behavior.
}
