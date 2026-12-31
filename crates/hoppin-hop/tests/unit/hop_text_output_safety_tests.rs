use crate::{HopFile, Project, import};
use hoppin_engine::runner::{self, RunOptions};

#[test]
fn text_output_rejects_unpreserved_settings_before_execution() {
    let dir = std::env::temp_dir().join(format!("hoppin-output-guard-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let xml = r#"<pipeline><info><name>safe-output</name></info><order>
      <hop><from>source</from><to>output</to><enabled>Y</enabled></hop></order>
      <transform><name>source</name><type>RowGenerator</type><limit>1</limit><fields>
        <field><name>code</name><type>String</type><nullif>00123</nullif></field>
      </fields></transform>
      <transform><name>output</name><type>TextFileOutput</type><separator>,</separator>
        <enclosure>"</enclosure><header>Y</header><footer>N</footer><format>UNIX</format>
        <compression>None</compression><encoding>UTF-8</encoding><outputopts/>
        <file><name>out.csv</name><extention/><fileopts/></file>
        <fields><field><name>code</name><type>String</type><fieldopts/></field></fields>
      </transform></pipeline>"#;
    let cases = [
        (
            "<format>UNIX</format>",
            "<format>unknown</format>",
            "format",
        ),
        (
            "<enclosure>\"</enclosure>",
            "<enclosure>複</enclosure>",
            "enclosure",
        ),
        (
            "<compression>None</compression>",
            "<compression>Zip</compression>",
            "compression",
        ),
        (
            "<compression>None</compression>",
            "<compression/><zipped-test/>",
            "unused",
        ),
        (
            "<outputopts/>",
            "<fileNameInField>Y</fileNameInField>",
            "fileNameInField",
        ),
        (
            "<encoding>UTF-8</encoding>",
            "<encoding>UTF-16LE</encoding>",
            "UTF-16",
        ),
        ("<fileopts/>", "<pad>Y</pad>", "padded"),
        ("<fileopts/>", "<fast_dump>Y</fast_dump>", "fast_dump"),
        ("<fileopts/>", "<splitevery>100</splitevery>", "splitevery"),
        (
            "<outputopts/>",
            "<ignore_fields>Y</ignore_fields>",
            "schema_definition",
        ),
        (
            "<fieldopts/>",
            "<trim_type>unknown</trim_type>",
            "trim_type",
        ),
        (
            "<type>String</type><fieldopts/>",
            "<type>Integer</type><format>0.0E0</format>",
            "format mask",
        ),
        (
            "<type>String</type><fieldopts/>",
            "<type>Integer</type><length>3</length>",
            "length",
        ),
        (
            "<type>String</type><fieldopts/>",
            "<type>Integer</type><precision>2</precision>",
            "precision",
        ),
    ];
    for (old, new, expected) in cases {
        let changed = if expected == "unused" {
            xml.replace("<compression>None</compression>", "<compression/>")
                .replace("<fileopts/>", "<zipped>Y</zipped>")
        } else {
            xml.replace(old, new)
        };
        let expected = if expected == "unused" {
            "compression"
        } else {
            expected
        };
        let file = HopFile::parse(changed.as_bytes()).unwrap();
        let error = import::convert(&file, &Project::find(&dir), &dir, &[]).unwrap_err();
        assert!(error.contains(expected), "{expected}: {error}");
        assert!(!error.contains("private-null-marker"));
        assert!(!dir.join("out.csv").exists());
    }
    // Hop's explicit None compression takes precedence over the old zipped flag.
    let safe = xml.replace("<fileopts/>", "<zipped>Y</zipped>");
    let file = HopFile::parse(safe.as_bytes()).unwrap();
    let imported = import::convert(&file, &Project::find(&dir), &dir, &[]).unwrap();
    runner::run(
        &imported.definition,
        &RunOptions {
            base_dir: dir.clone(),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(
        std::fs::read_to_string(dir.join("out.csv")).unwrap(),
        "code\n00123\n"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn string_length_cuts_and_pads_like_hop_and_formats_apply() {
    let dir = std::env::temp_dir().join(format!("hoppin-output-format-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let xml = r#"<pipeline><info><name>formats</name></info><order>
      <hop><from>source</from><to>output</to><enabled>Y</enabled></hop></order>
      <transform><name>source</name><type>DataGrid</type><data><line><item>abcdef</item><item>a</item><item>1.5</item><item>Y</item></line></data><fields>
        <field><name>cut</name><type>String</type></field><field><name>pad</name><type>String</type></field>
        <field><name>num</name><type>Number</type></field><field><name>flag</name><type>Boolean</type></field>
      </fields></transform>
      <transform><name>output</name><type>TextFileOutput</type><separator>;</separator><header>Y</header>
        <file><name>out</name><extention>csv</extention></file><fields>
        <field><name>cut</name><type>String</type><length>3</length></field>
        <field><name>pad</name><type>String</type><length>3</length></field>
        <field><name>num</name><type>Number</type><format>0.##</format><decimal>,</decimal></field>
        <field><name>flag</name><type>Boolean</type><format>Ja/Nee</format></field>
      </fields></transform></pipeline>"#;
    let file = crate::HopFile::parse(xml.as_bytes()).unwrap();
    let imported = crate::import::convert(&file, &crate::Project::find(&dir), &dir, &[]).unwrap();
    let def = hoppin_engine::definition::parse(&imported.definition.to_toml()).unwrap();
    hoppin_engine::runner::run(
        &def,
        &hoppin_engine::runner::RunOptions {
            base_dir: dir.clone(),
            fail_on_rejected: true,
            ..Default::default()
        },
    )
    .unwrap();
    let out = std::fs::read_to_string(dir.join("out.csv")).unwrap();
    assert_eq!(out.lines().nth(1), Some("abc;a  ;1,5;Ja"), "{out}");
    std::fs::remove_dir_all(dir).unwrap();
}
