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
        ("<fileopts/>", "<pad>Y</pad>", "padded"),
        ("<fileopts/>", "<fast_dump>Y</fast_dump>", "fast_dump"),
        (
            "<outputopts/>",
            "<enclosure_fix_disabled>Y</enclosure_fix_disabled>",
            "enclosure_fix_disabled",
        ),
        ("<fileopts/>", "<splitevery>100</splitevery>", "splitevery"),
        (
            "<outputopts/>",
            "<ignore_fields>Y</ignore_fields>",
            "schema_definition",
        ),
        (
            "<fieldopts/>",
            "<nullif>private-null-marker</nullif></field><field><name>other</name><type>String</type>",
            "nullif",
        ),
        (
            "<fieldopts/>",
            "<trim_type>unknown</trim_type>",
            "trim_type",
        ),
        ("<fieldopts/>", "<format>0000</format>", "format mask"),
        ("<fieldopts/>", "<length>3</length>", "length"),
        ("<fieldopts/>", "<precision>2</precision>", "precision"),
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
    // Null markers with forced quoting are not claimed to preserve Hop semantics.
    let forced = xml
        .replace("<outputopts/>", "<enclosure_forced>Y</enclosure_forced>")
        .replace("<fieldopts/>", "<nullif>private-null-marker</nullif>");
    let file = HopFile::parse(forced.as_bytes()).unwrap();
    let error = import::convert(&file, &Project::find(&dir), &dir, &[]).unwrap_err();
    assert!(error.contains("nullif") && !error.contains("private-null-marker"));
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
