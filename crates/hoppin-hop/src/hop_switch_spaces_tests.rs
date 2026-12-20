use super::*;
use hoppin_core::data::{DataType, Field, Row, Schema, Value};
use hoppin_engine::transform::{Switch, Transform};

#[test]
fn imported_switch_routes_padded_codes_separately() {
    let xml = r#"<pipeline><info><name>finance</name></info><transform><name>route</name><type>SwitchCase</type><fieldname>code</fieldname><cases><case><value> A </value><target_transform>padded</target_transform></case><case><value>A</value><target_transform>plain</target_transform></case><case><value> </value><target_transform>space</target_transform></case></cases></transform></pipeline>"#;
    let file = crate::HopFile::parse(xml.as_bytes()).unwrap();
    let steps = switch_case(&file.steps[0]).unwrap();
    let StepKind::Switch { column, cases, .. } = &steps[0].kind else {
        panic!("expected switch")
    };
    let mut switch = Switch::new(column.clone(), cases.clone(), false, false);
    switch
        .output_schema(&Schema::new(vec![Field::new("code", DataType::String)]))
        .unwrap();
    for (value, target) in [(" A ", "padded"), ("A", "plain"), (" ", "space")] {
        let row = Row {
            row: 1,
            values: vec![Value::Text(value.into())],
        };
        assert_eq!(switch.route(&row), Some(target));
    }
}
