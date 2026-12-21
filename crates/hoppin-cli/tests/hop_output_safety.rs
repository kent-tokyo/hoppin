use std::process::Command;

#[test]
fn incompatible_csv_output_is_reported_before_files_are_written() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("output.hpl");
    let output = dir.path().join("output.csv");
    std::fs::write(&output, "previous-data\n").unwrap();
    let xml = r#"<pipeline><info><name>safe</name></info><order>
      <hop><from>source</from><to>output</to><enabled>Y</enabled></hop></order>
      <transform><name>source</name><type>RowGenerator</type><limit>1</limit>
        <fields><field><name>code</name><type>String</type><nullif>00123</nullif></field></fields></transform>
      <transform><name>output</name><type>TextFileOutput</type><separator>,</separator><enclosure>"</enclosure>
        <header>Y</header><footer>N</footer><format>unknown</format><compression>None</compression>
        <file><name>output.csv</name><extention/></file></transform></pipeline>"#;
    std::fs::write(&source, xml).unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_hoppin"))
        .args([
            "hop",
            "import",
            "--dry-run",
            "--json",
            source.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(!result.status.success());
    let text = String::from_utf8(result.stdout).unwrap();
    assert!(
        text.contains("not_imported") && text.contains("format"),
        "{text}"
    );
    assert_eq!(std::fs::read_to_string(output).unwrap(), "previous-data\n");
    assert!(!dir.path().join("output.hoppin.toml").exists());
}
