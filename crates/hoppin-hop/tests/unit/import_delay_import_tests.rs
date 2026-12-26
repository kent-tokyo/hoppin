use super::*;

#[test]
fn field_delay_executes_rows_in_order() {
    let dir = std::env::temp_dir().join(format!("hoppin-delay-fields-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("delay.hpl");
    std::fs::write(&file, r#"<pipeline><info><name>delay</name></info>
<order><hop><from>grid</from><to>wait</to><enabled>Y</enabled></hop><hop><from>wait</from><to>out</to><enabled>Y</enabled></hop></order>
<transform><name>grid</name><type>DataGrid</type><fields><field><name>amount</name><type>String</type></field><field><name>scale</name><type>String</type></field></fields><data><line><item>1</item><item>ms</item></line><line><item>2</item><item>ms</item></line></data></transform>
<transform><name>wait</name><type>Delay</type><timeout_field>amount</timeout_field><scaletime_from_field>Y</scaletime_from_field><scaletime_field>scale</scaletime_field><scaletime>seconds</scaletime></transform><transform><name>out</name><type>TextFileOutput</type><separator>,</separator><header>Y</header><file><name>delay-output</name><extention>csv</extention></file><fields><field><name>amount</name><type>String</type></field><field><name>scale</name><type>String</type></field></fields></transform></pipeline>"#).unwrap();
    let definition = import(&file, &[]).unwrap().definition;
    let capture = std::sync::Arc::new(hoppin_engine::runner::Capture::new("out"));
    let options = hoppin_engine::runner::RunOptions {
        base_dir: dir.clone(),
        capture: Some(capture.clone()),
        ..Default::default()
    };
    hoppin_engine::runner::run(&definition, &options).unwrap();
    let rows = capture.rows.lock().unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(
        rows[0],
        vec![
            hoppin_core::data::Value::Text("1".into()),
            hoppin_core::data::Value::Text("ms".into())
        ]
    );
    assert_eq!(
        rows[1],
        vec![
            hoppin_core::data::Value::Text("2".into()),
            hoppin_core::data::Value::Text("ms".into())
        ]
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn fixed_and_field_delays_round_trip() {
    let dir = std::env::temp_dir().join(format!("hoppin-delay-import-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("delay.hpl");
    let xml = |settings: &str| {
        format!(
            r#"<pipeline><info><name>delay</name></info>
<order><hop><from>grid</from><to>wait</to><enabled>Y</enabled></hop></order>
<transform><name>grid</name><type>DataGrid</type><fields><field><name>a</name><type>String</type></field></fields><data><line><item>x</item></line></data></transform>
<transform><name>wait</name><type>Delay</type>{settings}</transform></pipeline>"#
        )
    };
    std::fs::write(
        &file,
        xml("<timeout>2</timeout><scaletime>seconds</scaletime>"),
    )
    .unwrap();
    let definition = import(&file, &[]).unwrap().definition;
    assert!(
        definition
            .steps
            .iter()
            .any(|s| matches!(s.kind, StepKind::Delay { millis: 2000 }))
    );
    assert_eq!(
        hoppin_engine::definition::parse(&definition.to_toml()).unwrap(),
        definition
    );
    for code in ["ms", "Milliseconds", "invalid", ""] {
        std::fs::write(
            &file,
            xml(&format!(
                "<timeout>1</timeout><scaletime>{code}</scaletime>"
            )),
        )
        .unwrap();
        let parsed = import(&file, &[]).unwrap().definition;
        assert!(
            parsed
                .steps
                .iter()
                .any(|s| matches!(s.kind, StepKind::Delay { millis: 1000 }))
        );
    }
    for value in ["-2", "invalid", ""] {
        std::fs::write(
            &file,
            xml(&format!(
                "<timeout>{value}</timeout><scaletime>seconds</scaletime>"
            )),
        )
        .unwrap();
        let parsed = import(&file, &[]).unwrap().definition;
        assert!(
            parsed
                .steps
                .iter()
                .any(|s| matches!(s.kind, StepKind::Delay { millis: 0 }))
        );
    }
    std::fs::write(
        &file,
        xml("<timeout_field>counter</timeout_field><scaletime>seconds</scaletime>"),
    )
    .unwrap();
    let dynamic = import(&file, &[]).unwrap().definition;
    assert!(dynamic.steps.iter().any(|step| matches!(&step.kind, StepKind::DynamicDelay { timeout_field: Some(field), .. } if field == "counter")));
    assert_eq!(
        hoppin_engine::definition::parse(&dynamic.to_toml()).unwrap(),
        dynamic
    );
    std::fs::remove_dir_all(dir).unwrap();
}
