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

#[test]
fn guarded_hop_output_rejects_unquoted_delimiters_before_replacing_file() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("output.hpl");
    let output = dir.path().join("output.csv");
    std::fs::write(&output, "previous-data\n").unwrap();
    let xml = r#"<pipeline><info><name>safe</name></info><order>
      <hop><from>source</from><to>output</to><enabled>Y</enabled></hop></order>
      <transform><name>source</name><type>RowGenerator</type><limit>1</limit>
        <fields><field><name>code</name><type>String</type><nullif>a,b</nullif></field></fields></transform>
      <transform><name>output</name><type>TextFileOutput</type><separator>,</separator><enclosure>"</enclosure>
        <enclosure_forced>N</enclosure_forced><enclosure_fix_disabled>Y</enclosure_fix_disabled>
        <header>Y</header><format>UNIX</format><file><name>output.csv</name><extention/></file></transform></pipeline>"#;
    std::fs::write(&source, xml).unwrap();
    let binary = env!("CARGO_BIN_EXE_hoppin");
    let imported = Command::new(binary)
        .args([
            "hop",
            "import",
            "--guard-csv",
            "--json",
            source.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        imported.status.success(),
        "{}",
        String::from_utf8_lossy(&imported.stdout)
    );
    let toml = dir.path().join("output.hoppin.toml");
    let text = std::fs::read_to_string(&toml).unwrap();
    assert!(text.contains("validate-csv = true"), "{text}");
    let result = Command::new(binary)
        .args(["run", "--json", toml.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        !result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stdout)
    );
    assert_eq!(std::fs::read_to_string(&output).unwrap(), "previous-data\n");
    let no_separator = xml.replace("<format>UNIX</format>", "<format>None</format>");
    std::fs::write(&source, no_separator).unwrap();
    let dry = Command::new(binary)
        .args([
            "hop",
            "import",
            "--guard-csv",
            "--dry-run",
            "--json",
            source.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        !dry.status.success(),
        "{}",
        String::from_utf8_lossy(&dry.stdout)
    );
    assert!(String::from_utf8_lossy(&dry.stdout).contains("record terminators"));
    assert_eq!(std::fs::read_to_string(output).unwrap(), "previous-data\n");
}

#[test]
fn javascript_import_diagnostics_do_not_expose_notification_content() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("hook.hpl");
    let xml = r#"<pipeline><info><name>hook</name></info><order>
      <hop><from>source</from><to>script</to><enabled>Y</enabled></hop></order>
      <transform><name>source</name><type>RowGenerator</type><limit>1</limit>
        <fields><field><name>payload</name><type>String</type><nullif>safe</nullif></field></fields></transform>
      <transform><name>script</name><type>ScriptValueMod</type><jsScripts><jsScript>
        <jsScript_type>0</jsScript_type><jsScript_script><![CDATA[
          payload = "secret-notification-body";
          if (payload) { payload = "https://secret.example/hook"; }
          // A Java call keeps the script unsupported, so it gets a diagnostic.
          java.lang.System.out.println(payload);
        ]]></jsScript_script></jsScript></jsScripts>
        <fields><field><name>payload</name><type>String</type><replace>Y</replace></field></fields>
      </transform></pipeline>"#;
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
    let report = format!(
        "{}{}",
        String::from_utf8_lossy(&result.stdout),
        String::from_utf8_lossy(&result.stderr)
    );
    assert!(
        report.contains("not_imported") && report.contains("line"),
        "{report}"
    );
    assert!(
        !report.contains("secret-notification-body") && !report.contains("secret.example"),
        "{report}"
    );
    assert!(!dir.path().join("hook.hoppin.toml").exists());
}
