use crate::{HopFile, Project, import};
use hoppin_core::data::Value;
use hoppin_engine::runner::{self, Capture, RunOptions};
use std::sync::Arc;

#[test]
fn generator_preserves_string_constants() {
    let dir = std::env::temp_dir().join(format!("hoppin-generator-text-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let xml = r#"<pipeline><info><name>finance</name></info>
    <order><hop><from>generate</from><to>output</to><enabled>Y</enabled></hop></order>
    <transform><name>generate</name><type>RowGenerator</type><limit>2</limit><fields>
      <field><name>entity</name><type>String</type><nullif> JP 01 </nullif></field>
      <field><name>space</name><type>String</type><nullif> </nullif></field>
      <field><name>amount</name><type>Integer</type><nullif> 42 </nullif></field>
      <field><name>empty</name><type>String</type><nullif>ignored</nullif><set_empty_string>Y</set_empty_string></field>
    </fields></transform>
    <transform><name>output</name><type>TextFileOutput</type><separator>,</separator><header>Y</header><file><name>result</name><extention>csv</extention></file></transform></pipeline>"#;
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
    let row = vec![
        Value::Text(" JP 01 ".into()),
        Value::Text(" ".into()),
        Value::Int(42),
        Value::Null,
    ];
    assert_eq!(*capture.rows.lock().unwrap(), vec![row.clone(), row]);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn legacy_generator_values_require_opt_in_and_reject_conflicts() {
    let dir = std::env::temp_dir().join(format!("hoppin-generator-legacy-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("hook.hpl");
    let xml = r#"<pipeline><info><name>hook</name></info>
    <transform><name>source</name><type>RowGenerator</type><limit>1</limit>
      <fields><field><name>payload</name><type>String</type>
        <nullif/><value> {"text":"test"} </value>
      </field></fields>
    </transform></pipeline>"#;
    std::fs::write(&file, xml).unwrap();
    let standard = import::import(&file, &[]).unwrap();
    assert!(
        standard
            .notes
            .iter()
            .any(|n| n.contains("payload") && n.contains("value"))
    );
    assert!(!standard.notes.join("\n").contains("test"));
    let legacy = import::import_with_generator_values(&file, &[], true).unwrap();
    assert!(legacy.definition.to_toml().contains(r#" {"text":"test"} "#));
    assert!(!legacy.notes.join("\n").contains("test"));
    std::fs::write(
        &file,
        xml.replace("<nullif/>", r#"<nullif> {"text":"test"} </nullif>"#),
    )
    .unwrap();
    let equal = import::import(&file, &[]).unwrap();
    assert!(
        !equal
            .notes
            .iter()
            .any(|note| note.contains("value element"))
    );
    std::fs::write(
        &file,
        xml.replace("<nullif/>", "<nullif>different</nullif>"),
    )
    .unwrap();
    let error = import::import_with_generator_values(&file, &[], true).unwrap_err();
    assert!(error.contains("payload"));
    assert!(!error.contains("different") && !error.contains("test"));
    std::fs::write(
        &file,
        xml.replace(
            "<nullif/>",
            "<nullif/><set_empty_string>Y</set_empty_string>",
        ),
    )
    .unwrap();
    assert!(import::import_with_generator_values(&file, &[], true).is_err());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn windows31j_unrepresentable_escape_keeps_first_record_and_multiline_field() {
    let dir = std::env::temp_dir().join(format!("hoppin-cp932-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("input.csv"), b"00123,\"first\nsecond\"\r\n").unwrap();
    let xml = r#"<pipeline><info><name>input</name></info>
    <order><hop><from>input</from><to>output</to><enabled>Y</enabled></hop></order>
    <transform><name>input</name><type>TextFileInput2</type>
      <header>N</header><nr_headerlines>1</nr_headerlines><encoding>Windows-31J</encoding>
      <separator>,</separator><enclosure>"</enclosure><escapechar>␛</escapechar><enclosure_breaks>Y</enclosure_breaks>
      <file><name>input.csv</name></file>
      <fields><field><name>code</name><type>String</type></field><field><name>memo</name><type>String</type></field></fields>
    </transform>
    <transform><name>output</name><type>TextFileOutput</type><separator>,</separator><enclosure>"</enclosure><enclosure_forced>Y</enclosure_forced><header>Y</header><file><name>result.csv</name><extention/></file></transform>
    </pipeline>"#;
    let file = HopFile::parse(xml.as_bytes()).unwrap();
    let imported = import::convert(&file, &Project::find(&dir), &dir, &[]).unwrap();
    assert!(imported.notes.iter().any(|note| note.contains("U+241B")));
    runner::run(
        &imported.definition,
        &RunOptions {
            base_dir: dir.clone(),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(
        std::fs::read_to_string(dir.join("result.csv")).unwrap(),
        "\"code\",\"memo\"\n\"00123\",\"first\nsecond\"\n"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn rowmeta_null_error_aborts_and_keeps_previous_output() {
    let dir = std::env::temp_dir().join(format!("hoppin-rowmeta-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let xml = r#"<pipeline><info><name>rowmeta</name></info><order>
      <hop><from>source</from><to>check</to><enabled>Y</enabled></hop>
      <hop><from>check</from><to>output</to><enabled>Y</enabled></hop>
    </order>
    <transform><name>source</name><type>RowGenerator</type><limit>1</limit>
      <fields><field><name>ym</name><type>String</type><nullif/></field></fields></transform>
    <transform><name>check</name><type>ScriptValueMod</type><jsScripts><jsScript>
      <jsScript_type>0</jsScript_type><jsScript_script><![CDATA[
      var i = rowMeta.indexOfValue("ym");
      if (row[i] == null) { pipeline_Status = ERROR_PIPELINE; }
      ]]></jsScript_script></jsScript></jsScripts><fields/></transform>
    <transform><name>output</name><type>TextFileOutput</type><separator>,</separator><header>Y</header>
      <file><name>out.csv</name><extention/></file></transform></pipeline>"#;
    let path = dir.join("out.csv");
    std::fs::write(&path, "old\n").unwrap();
    for (input, succeeds) in [
        (xml.to_owned(), false),
        (
            xml.replace("<nullif/>", "<nullif>2024/02/29</nullif>"),
            true,
        ),
    ] {
        let file = HopFile::parse(input.as_bytes()).unwrap();
        let imported = import::convert(&file, &Project::find(&dir), &dir, &[]).unwrap();
        let definition = hoppin_engine::definition::parse(&imported.definition.to_toml()).unwrap();
        let result = runner::run(
            &definition,
            &RunOptions {
                base_dir: dir.clone(),
                ..Default::default()
            },
        );
        assert_eq!(result.is_ok(), succeeds, "{result:?}");
        if !succeeds {
            assert_eq!(std::fs::read_to_string(&path).unwrap(), "old\n");
        }
    }
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "ym\n2024/02/29\n");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn javascript_numeric_cleanup_executes_on_imported_pipeline() {
    let dir = std::env::temp_dir().join(format!("hoppin-js-numeric-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let xml = r#"<pipeline><info><name>number</name></info><order>
      <hop><from>source</from><to>script</to><enabled>Y</enabled></hop>
      <hop><from>script</from><to>output</to><enabled>Y</enabled></hop>
    </order><transform><name>source</name><type>RowGenerator</type><limit>1</limit>
    <fields><field><name>ym</name><type>String</type><nullif>INPUT</nullif></field></fields></transform>
    <transform><name>script</name><type>ScriptValueMod</type><jsScripts><jsScript>
    <jsScript_type>0</jsScript_type><jsScript_script><![CDATA[
      ym = String(ym).replace(/,/g,"").replace(/\.0$/,"");
    ]]></jsScript_script></jsScript></jsScripts>
    <fields><field><name>ym</name><rename>ym</rename><type>String</type><replace>Y</replace></field></fields></transform>
    <transform><name>output</name><type>TextFileOutput</type><separator>,</separator><header>Y</header>
    <file><name>out.csv</name><extention/></file></transform></pipeline>"#;
    for (source, expected) in [
        ("1,234,567.0", "1234567"),
        ("1,200.05", "1200.05"),
        ("", "null"),
    ] {
        let file = HopFile::parse(xml.replace("INPUT", source).as_bytes()).unwrap();
        let imported = import::convert(&file, &Project::find(&dir), &dir, &[]).unwrap();
        let definition = hoppin_engine::definition::parse(&imported.definition.to_toml()).unwrap();
        runner::run(
            &definition,
            &RunOptions {
                base_dir: dir.clone(),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(
            std::fs::read_to_string(dir.join("out.csv")).unwrap(),
            format!("ym\n{expected}\n")
        );
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn javascript_string_operations_execute_after_import() {
    let dir = std::env::temp_dir().join(format!("hoppin-js-string-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let xml = r#"<pipeline><info><name>strings</name></info><order>
      <hop><from>source</from><to>script</to><enabled>Y</enabled></hop>
      <hop><from>script</from><to>output</to><enabled>Y</enabled></hop></order>
      <transform><name>source</name><type>RowGenerator</type><limit>1</limit><fields>
        <field><name>value</name><type>String</type><nullif>A😀B😀</nullif></field>
      </fields></transform>
      <transform><name>script</name><type>ScriptValueMod</type><jsScripts><jsScript>
        <jsScript_type>0</jsScript_type><jsScript_script><![CDATA[
          var n = value.length;
          var first = value.indexOf("😀");
          var last = value.lastIndexOf("😀");
          var part = value.substring(3, 1);
          var tail = value.slice(-2);
          var c = value.charAt(3);
          var found = value.includes("B");
          var begin = value.startsWith("A");
          var end = value.endsWith("😀");
          var replaced = value.replace("😀", "X");
        ]]></jsScript_script></jsScript></jsScripts><fields>
        <field><name>n</name><type>Integer</type></field><field><name>first</name><type>Integer</type></field>
        <field><name>last</name><type>Integer</type></field><field><name>part</name><type>String</type></field>
        <field><name>tail</name><type>String</type></field><field><name>c</name><type>String</type></field>
        <field><name>found</name><type>Boolean</type></field><field><name>begin</name><type>Boolean</type></field>
        <field><name>end</name><type>Boolean</type></field><field><name>replaced</name><type>String</type></field>
      </fields></transform>
      <transform><name>output</name><type>TextFileOutput</type><separator>,</separator><header>Y</header>
        <file><name>out.csv</name><extention/></file></transform></pipeline>"#;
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
    assert_eq!(
        *capture.rows.lock().unwrap(),
        vec![vec![
            Value::Text("A😀B😀".into()),
            Value::Int(6),
            Value::Int(1),
            Value::Int(4),
            Value::Text("😀".into()),
            Value::Text("😀".into()),
            Value::Text("B".into()),
            Value::Bool(true),
            Value::Bool(true),
            Value::Bool(true),
            Value::Text("AXB😀".into()),
        ]]
    );
    // An unpaired surrogate cannot be represented in the output type. With
    // strict rejection enabled it must not replace the previous output.
    std::fs::write(dir.join("out.csv"), "old\n").unwrap();
    let unsafe_xml = xml.replace("value.charAt(3)", "value.charAt(1)");
    let unsafe_file = HopFile::parse(unsafe_xml.as_bytes()).unwrap();
    let unsafe_import = import::convert(&unsafe_file, &Project::find(&dir), &dir, &[]).unwrap();
    let unsafe_definition =
        hoppin_engine::definition::parse(&unsafe_import.definition.to_toml()).unwrap();
    assert!(
        runner::run(
            &unsafe_definition,
            &RunOptions {
                base_dir: dir.clone(),
                fail_on_rejected: true,
                ..Default::default()
            }
        )
        .is_err()
    );
    assert_eq!(
        std::fs::read_to_string(dir.join("out.csv")).unwrap(),
        "old\n"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn javascript_literals_preserve_values_through_import_and_execution() {
    let dir = std::env::temp_dir().join(format!("hoppin-js-literals-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let template = r#"<pipeline><info><name>literal</name></info><order>
      <hop><from>source</from><to>script</to><enabled>Y</enabled></hop>
      <hop><from>script</from><to>output</to><enabled>Y</enabled></hop></order>
      <transform><name>source</name><type>RowGenerator</type><limit>1</limit><fields>
        <field><name>payload</name><type>String</type><nullif>seed</nullif></field>
      </fields></transform>
      <transform><name>script</name><type>ScriptValueMod</type><jsScripts><jsScript>
        <jsScript_type>0</jsScript_type><jsScript_script><![CDATA[SCRIPT]]></jsScript_script>
      </jsScript></jsScripts><fields><field><name>payload</name><type>String</type><replace>Y</replace></field></fields></transform>
      <transform><name>output</name><type>TextFileOutput</type><separator>,</separator><enclosure>"</enclosure><header>Y</header>
        <file><name>out.csv</name><extention/></file></transform></pipeline>"#;
    let cases = [
        (r#"payload = "first\nsecond";"#, "first\nsecond"),
        (r#"payload = "first\rsecond";"#, "first\rsecond"),
        (r#"payload = "a\tb";"#, "a\tb"),
        (r#"payload = "\b\f\v\0";"#, "\u{8}\u{c}\u{b}\0"),
        (r#"payload = "\x41\x42";"#, "AB"),
        (r#"payload = "\u65e5\u672c";"#, "日本"),
        (r#"payload = "\uD83D\uDE00";"#, "😀"),
        (
            r#"payload = "{\"text\":\"it's ready\"}";"#,
            "{\"text\":\"it's ready\"}",
        ),
        ("payload = \"a\\\r\nb\";", "ab"),
        (r#"payload = "C:\\temp\\data";"#, r"C:\temp\data"),
    ];
    for (script, expected) in cases {
        let xml = template.replace("SCRIPT", script);
        let file = HopFile::parse(xml.as_bytes()).unwrap();
        let imported = import::convert(&file, &Project::find(&dir), &dir, &[]).unwrap();
        let definition = hoppin_engine::definition::parse(&imported.definition.to_toml()).unwrap();
        let capture = Arc::new(Capture::new("output"));
        runner::run(
            &definition,
            &RunOptions {
                base_dir: dir.clone(),
                capture: Some(capture.clone()),
                fail_on_rejected: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(
            *capture.rows.lock().unwrap(),
            vec![vec![Value::Text(expected.into())]],
            "{script}"
        );
    }
    std::fs::remove_dir_all(dir).unwrap();
}
