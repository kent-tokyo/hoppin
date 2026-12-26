use super::*;
#[test]
fn preserves_text_defaults() {
    let xml = r#"<pipeline><info><name>test</name></info><transform><name>lookup</name><type>StreamLookup</type><from>reference</from><lookup><key><name>code</name><field>code</field></key><value><name>label</name><rename>result</rename><default> 未分類 </default><type>String</type></value></lookup></transform></pipeline>"#;
    let file = crate::HopFile::parse(xml.as_bytes()).unwrap();
    let steps = stream_lookup(&file.steps[0], &mut Vec::new()).unwrap();
    match &steps[0].kind {
        StepKind::Lookup { defaults, .. } => {
            assert_eq!(defaults, &vec![("result".into(), " 未分類 ".into())])
        }
        other => panic!("unexpected step {other:?}"),
    }
}
