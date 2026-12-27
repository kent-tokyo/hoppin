use super::*;

#[test]
fn tree_becomes_template() {
    let xml = r#"<transform><name>x</name><type>AdvancedXMLOutput</type>
<encoding>UTF-8</encoding><compact_file>N</compact_file><create_empty_element>Y</create_empty_element>
<file><name>out/o</name><extension>xml</extension><split>N</split><zipped>N</zipped></file>
<tree><name>regions</name><kind>Element</kind><children>
  <node><name>region</name><kind>Element</kind><group_by>Y</group_by><mapped_field>region</mapped_field><children>
    <node><name>code</name><kind>Attribute</kind><mapped_field>region</mapped_field></node>
    <node><name>line</name><kind>Element</kind><loop>Y</loop><children>
      <node><name>price</name><kind>Element</kind><mapped_field>price</mapped_field><format>0.00</format></node>
      <node><name>x</name><kind>DocumentFragment</kind><mapped_field>extra</mapped_field><strip_outer_fragment_element>Y</strip_outer_fragment_element></node>
    </children></node>
  </children></node>
</children></tree></transform>"#;
    let el = crate::xml::parse(xml.as_bytes()).unwrap();
    let s = Step {
        name: "x".into(),
        type_id: "AdvancedXMLOutput".into(),
        connection: None,
        runs: Vec::new(),
        variables: Default::default(),
        sets_variables: Default::default(),
        element: el,
    };
    let mut notes = Vec::new();
    let steps = advanced(&s, &mut notes).unwrap();
    let StepKind::Calc { columns } = &steps[0].kind else {
        panic!()
    };
    assert_eq!(
        columns[0],
        (
            "price (0.00)".to_string(),
            "to_text(round_half_even(price, 2))".to_string()
        )
    );
    let StepKind::XmlOutput { file, template, .. } = &steps[1].kind else {
        panic!()
    };
    assert_eq!(file, "out/o.xml");
    assert_eq!(
        template,
        r#"<regions>
  <region hoppin:each="region" code="{region}">
    <line hoppin:each="row">
      <price>{price (0.00)}</price>
      <hoppin:xml column="extra" strip="true"/>
    </line>
  </region>
</regions>
"#
    );
    hoppin_engine::xml_out::Template::parse(template).unwrap();
}

#[test]
fn plain_output_writes_one_element_per_row() {
    let xml = r#"<transform><name>x</name><type>XMLOutput</type><copies>1</copies>
<fields><field><name>f1</name><element>one</element><content_type>Element</content_type></field>
<field><name>id</name><content_type>Attribute</content_type></field></fields>
<file><name>out/o</name><extension>xml</extension><split>N</split><omit_null_values>Y</omit_null_values></file>
<xml_main_element>Rows</xml_main_element><xml_repeat_element>Row</xml_repeat_element></transform>"#;
    let s = Step {
        name: "x".into(),
        type_id: "XMLOutput".into(),
        connection: None,
        runs: Vec::new(),
        variables: Default::default(),
        sets_variables: Default::default(),
        element: crate::xml::parse(xml.as_bytes()).unwrap(),
    };
    let steps = plain(&s, &mut Vec::new()).unwrap();
    let StepKind::XmlOutput {
        template,
        empty_elements,
        ..
    } = &steps[0].kind
    else {
        panic!()
    };
    assert!(!empty_elements);
    assert_eq!(
        template,
        "<Rows>\n  <Row hoppin:each=\"row\" id=\"{id}\">\n    <one>{f1}</one>\n  </Row>\n</Rows>\n"
    );
    hoppin_engine::xml_out::Template::parse(template).unwrap();
}
