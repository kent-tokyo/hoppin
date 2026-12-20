//! Hop Replace in String preserves the exact search text.
use crate::{HopFile, Project, import};
use hoppin_core::data::Value;
use hoppin_engine::runner::{self, Capture, RunOptions};
use std::sync::Arc;

#[test]
fn imported_replacement_preserves_whitespace_searches() {
    let dir =
        std::env::temp_dir().join(format!("hoppin-hop-replace-spaces-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let xml = r#"<pipeline><info><name>codes</name></info><order><hop><from>input</from><to>replace</to><enabled>Y</enabled></hop><hop><from>replace</from><to>output</to><enabled>Y</enabled></hop></order>
    <transform><name>input</name><type>DataGrid</type><fields><field><name>code</name><type>String</type></field></fields><data><line><item> JP 01　元 </item></line></data></transform>
    <transform><name>replace</name><type>ReplaceString</type><fields>
    <field><in_stream_name>code</in_stream_name><out_stream_name>compact</out_stream_name><replace_string> </replace_string><replace_by_string></replace_by_string><case_sensitive>Y</case_sensitive><use_regex>N</use_regex><set_empty_string>Y</set_empty_string></field>
    <field><in_stream_name>code</in_stream_name><out_stream_name>prefix</out_stream_name><replace_string> JP </replace_string><replace_by_string>APAC/</replace_by_string><case_sensitive>Y</case_sensitive><use_regex>N</use_regex></field>
    <field><in_stream_name>code</in_stream_name><out_stream_name>wide</out_stream_name><replace_string>　</replace_string><replace_by_string>-</replace_by_string><case_sensitive>Y</case_sensitive><use_regex>N</use_regex></field>
    <field><in_stream_name>code</in_stream_name><out_stream_name>regex</out_stream_name><replace_string> +</replace_string><replace_by_string>_</replace_by_string><case_sensitive>Y</case_sensitive><use_regex>Y</use_regex></field>
    </fields></transform><transform><name>output</name><type>TextFileOutput</type><separator>,</separator><header>Y</header><file><name>out</name><extention>csv</extention></file></transform></pipeline>"#;
    let imported = import::convert(
        &HopFile::parse(xml.as_bytes()).unwrap(),
        &Project::find(&dir),
        &dir,
        &[],
    )
    .unwrap();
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
    let schema = capture.schema.lock().unwrap().clone().unwrap();
    let rows = capture.rows.lock().unwrap();
    for (column, expected) in [
        ("compact", "JP01　元"),
        ("prefix", "APAC/01　元 "),
        ("wide", " JP 01-元 "),
        ("regex", "_JP_01　元_"),
    ] {
        assert_eq!(
            rows[0][schema.index_of(column).unwrap()],
            Value::Text(expected.into()),
            "{column}"
        );
    }
    drop(rows);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn missing_or_empty_search_still_fails() {
    for xml in [
        "<field><in_stream_name>code</in_stream_name></field>",
        "<field><in_stream_name>code</in_stream_name><replace_string/></field>",
    ] {
        let field = crate::xml::parse(xml.as_bytes()).unwrap();
        assert!(
            super::replace_string(&field)
                .unwrap_err()
                .contains("nothing to search")
        );
    }
}

#[test]
#[ignore = "requires HOPPIN_HOP_TRANSFORMS pointing to a writable copy of the pinned Hop transforms project"]
fn official_replace_string_golden() {
    let project = std::path::PathBuf::from(std::env::var_os("HOPPIN_HOP_TRANSFORMS").unwrap());
    let source = project.join("0026-replace-in-string.hpl");
    let test_path = project.join("metadata/unit-test/0026-replace-in-string UNIT.json");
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
