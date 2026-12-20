//! Hop composite conditions are evaluated from left to right.
use crate::{HopFile, Project, import};
use hoppin_core::data::{DataType, Field, Schema, Value};
use hoppin_engine::runner::{self, Capture, RunOptions};
use std::sync::Arc;

fn condition_xml() -> &'static str {
    r#"<condition><conditions>
    <condition><leftvalue>a</leftvalue><function>=</function><value><type>Integer</type><text>1</text></value></condition>
    <condition><operator>OR</operator><leftvalue>b</leftvalue><function>=</function><value><type>Integer</type><text>1</text></value></condition>
    <condition><operator>AND</operator><leftvalue>c</leftvalue><function>=</function><value><type>Integer</type><text>1</text></value></condition>
    </conditions></condition>"#
}

#[test]
fn evaluates_composite_conditions_in_hop_order_for_all_inputs() {
    let e = crate::xml::parse(condition_xml().as_bytes()).unwrap();
    let expression = super::condition(&e).unwrap();
    let mut parsed = hoppin_engine::expr::parse(&expression).unwrap();
    let schema = Schema::new(
        ["a", "b", "c"]
            .map(|n| Field::new(n, DataType::Integer))
            .to_vec(),
    );
    parsed.resolve(&schema).unwrap();
    for a in 0..=1 {
        for b in 0..=1 {
            for c in 0..=1 {
                let result = parsed
                    .value(&[Value::Int(a), Value::Int(b), Value::Int(c)])
                    .unwrap()
                    .into_owned();
                assert_eq!(
                    result,
                    Value::Bool((a == 1 || b == 1) && c == 1),
                    "{a},{b},{c}: {expression}"
                );
            }
        }
    }
}

#[test]
fn imported_filter_routes_rows_using_left_to_right_grouping() {
    let dir = std::env::temp_dir().join(format!("hoppin-filter-order-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let xml = format!(
        r#"<pipeline><info><name>finance</name></info>
    <order><hop><from>input</from><to>filter</to><enabled>Y</enabled></hop><hop><from>filter</from><to>output</to><enabled>Y</enabled></hop><hop><from>filter</from><to>other</to><enabled>Y</enabled></hop></order>
    <transform><name>input</name><type>DataGrid</type><fields><field><name>a</name><type>Integer</type></field><field><name>b</name><type>Integer</type></field><field><name>c</name><type>Integer</type></field></fields><data><line><item>1</item><item>0</item><item>0</item></line><line><item>1</item><item>0</item><item>1</item></line><line><item>0</item><item>1</item><item>1</item></line><line><item>0</item><item>1</item><item>0</item></line></data></transform>
    <transform><name>filter</name><type>FilterRows</type><send_true_to>output</send_true_to><send_false_to>other</send_false_to><compare>{}</compare></transform>
    <transform><name>output</name><type>TextFileOutput</type><separator>,</separator><header>Y</header><file><name>result</name><extention>csv</extention></file></transform><transform><name>other</name><type>Dummy</type></transform></pipeline>"#,
        condition_xml()
    );
    let file = HopFile::parse(xml.as_bytes()).unwrap();
    let imported = import::convert(&file, &Project::find(&dir), &dir, &[]).unwrap();
    let def = hoppin_engine::definition::parse(&imported.definition.to_toml()).unwrap();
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
            vec![Value::Int(1), Value::Int(0), Value::Int(1)],
            vec![Value::Int(0), Value::Int(1), Value::Int(1)]
        ]
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn true_and_nested_negation_do_not_require_a_field() {
    for (negated, expected) in [("N", "true"), ("Y", "false")] {
        let xml =
            format!("<condition><negated>{negated}</negated><function>TRUE</function></condition>");
        let e = crate::xml::parse(xml.as_bytes()).unwrap();
        assert_eq!(super::condition(&e).unwrap(), expected);
    }
    let e = crate::xml::parse(b"<condition><negated>Y</negated><conditions><condition><function>TRUE</function></condition><condition><operator>AND NOT</operator><function>TRUE</function></condition></conditions></condition>").unwrap();
    let mut expr = hoppin_engine::expr::parse(&super::condition(&e).unwrap()).unwrap();
    expr.resolve(&Schema::new(vec![])).unwrap();
    assert_eq!(expr.value(&[]).unwrap().into_owned(), Value::Bool(true));
}

#[test]
#[ignore = "requires HOPPIN_HOP_TRANSFORMS pointing to a writable copy of the pinned Hop transforms project"]
fn official_filter_rows_golden_regression() {
    let project = std::path::PathBuf::from(std::env::var_os("HOPPIN_HOP_TRANSFORMS").unwrap());
    for name in ["0057-filter-rows-basic", "0057-filter-rows-basic-old"] {
        let source = project.join(format!("{name}.hpl"));
        let test_path = project.join(format!("metadata/unit-test/{name} UNIT.json"));
        let test = crate::import_test::import_test(&test_path).unwrap();
        let converted = import::import(&source, &[]).unwrap();
        std::fs::write(
            crate::import_wf::imported_name(&source.to_string_lossy()),
            converted.definition.to_toml(),
        )
        .unwrap();
        let params = vec![(
            "PROJECT_HOME".into(),
            project.to_string_lossy().into_owned(),
        )];
        let failures = hoppin_engine::unit_test::run(&test.test, &test_path, &params, &[]).unwrap();
        assert!(failures.is_empty(), "{name}: {failures:#?}");
    }
}

#[test]
fn join_rows_honors_negated_true_without_a_left_field() {
    let dir = std::env::temp_dir().join(format!("hoppin-join-true-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for (negated, expected) in [("N", 1), ("Y", 0)] {
        let xml = format!(
            r#"<pipeline><info><name>join</name></info><order>
        <hop><from>left</from><to>join</to><enabled>Y</enabled></hop><hop><from>right</from><to>join</to><enabled>Y</enabled></hop><hop><from>join</from><to>output</to><enabled>Y</enabled></hop></order>
        <transform><name>left</name><type>DataGrid</type><fields><field><name>a</name><type>String</type></field></fields><data><line><item>A</item></line></data></transform>
        <transform><name>right</name><type>DataGrid</type><fields><field><name>b</name><type>String</type></field></fields><data><line><item>B</item></line></data></transform>
        <transform><name>join</name><type>JoinRows</type><main>left</main><compare><condition><function>TRUE</function><negated>{negated}</negated></condition></compare></transform>
        <transform><name>output</name><type>TextFileOutput</type><separator>,</separator><header>Y</header><file><name>result</name><extention>csv</extention></file></transform></pipeline>"#
        );
        let file = HopFile::parse(xml.as_bytes()).unwrap();
        let imported = import::convert(&file, &Project::find(&dir), &dir, &[]).unwrap();
        let def = hoppin_engine::definition::parse(&imported.definition.to_toml()).unwrap();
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
        assert_eq!(
            capture.rows.lock().unwrap().len(),
            expected,
            "negated={negated}"
        );
    }
    std::fs::remove_dir_all(dir).unwrap();
}
