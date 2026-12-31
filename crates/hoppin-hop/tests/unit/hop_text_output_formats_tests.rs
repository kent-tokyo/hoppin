use crate::{HopFile, Project, import};
use hoppin_engine::runner::{self, RunOptions};

#[test]
fn hop_text_output_formats_execute_after_toml_round_trip() {
    let dir = std::env::temp_dir().join(format!("hoppin-output-formats-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let xml = r#"<pipeline><info><name>formats</name></info><order>
    <hop><from>source</from><to>output</to><enabled>Y</enabled></hop></order>
    <transform><name>source</name><type>RowGenerator</type><limit>1</limit><fields>
      <field><name>code</name><type>String</type><nullif>VALUE</nullif></field></fields></transform>
    <transform><name>output</name><type>TextFileOutput</type><separator>,</separator>
      <enclosure>"</enclosure><enclosure_forced>N</enclosure_forced><header>Y</header><footer>N</footer>
      <format>UNIX</format><compression>None</compression><encoding>UTF-8</encoding><endedLine/>
      <file><name>out.csv</name><extention/></file></transform></pipeline>"#;
    let cases: Vec<(&str, &str, &[u8])> = vec![
        ("<header>Y</header>", "<header>N</header>", b"00123\n"),
        (
            "<footer>N</footer>",
            "<footer>Y</footer>",
            b"code\n00123\ncode\n",
        ),
        (
            "<format>UNIX</format>",
            "<format>DOS</format>",
            b"code\r\n00123\r\n",
        ),
        (
            "<format>UNIX</format>",
            "<format>CR</format>",
            b"code\r00123\r",
        ),
        (
            "<format>UNIX</format>",
            "<format>None</format>",
            b"code00123",
        ),
        (
            "<endedLine/>",
            "<endedLine>END</endedLine>",
            b"code\n00123\nEND",
        ),
        (
            "<enclosure>\"</enclosure>",
            "<enclosure/>",
            b"code\n00123\n",
        ),
        (
            "<enclosure>\"</enclosure>",
            "<enclosure>'</enclosure>",
            b"code\n00123\n",
        ),
        (
            "<enclosure_forced>N</enclosure_forced>",
            "<enclosure_forced>Y</enclosure_forced>",
            b"\"code\"\n\"00123\"\n",
        ),
    ];
    for (old, new, expected) in cases {
        let data = xml.replace("VALUE", "00123").replace(old, new);
        let file = HopFile::parse(data.as_bytes()).unwrap();
        let imported = import::convert(&file, &Project::find(&dir), &dir, &[]).unwrap();
        let toml = imported.definition.to_toml();
        let definition = hoppin_engine::definition::parse(&toml).unwrap();
        runner::run(
            &definition,
            &RunOptions {
                base_dir: dir.clone(),
                ..Default::default()
            },
        )
        .unwrap_or_else(|e| panic!("{new}: {e}\n{toml}"));
        assert_eq!(
            std::fs::read(dir.join("out.csv")).unwrap(),
            expected,
            "{new}\n{toml}"
        );
    }
    // An empty enclosure stays disabled even if the Hop force flag is set.
    let data = xml
        .replace("VALUE", "00123")
        .replace("<enclosure>\"</enclosure>", "<enclosure/>")
        .replace(
            "<enclosure_forced>N</enclosure_forced>",
            "<enclosure_forced>Y</enclosure_forced>",
        );
    let file = HopFile::parse(data.as_bytes()).unwrap();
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
        std::fs::read(dir.join("out.csv")).unwrap(),
        b"code\n00123\n"
    );
    // Custom enclosure escapes embedded enclosure bytes and quote-all applies to the header.
    let data = xml
        .replace("VALUE", "a'b")
        .replace("<enclosure>\"</enclosure>", "<enclosure>'</enclosure>")
        .replace(
            "<enclosure_forced>N</enclosure_forced>",
            "<enclosure_forced>Y</enclosure_forced>",
        );
    let file = HopFile::parse(data.as_bytes()).unwrap();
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
        std::fs::read(dir.join("out.csv")).unwrap(),
        b"'code'\n'a''b'\n"
    );
    // A trailer is encoded without inserting an extra BOM or newline.
    let data = xml
        .replace("VALUE", "00123")
        .replace(
            "<encoding>UTF-8</encoding>",
            "<encoding>Windows-31J</encoding>",
        )
        .replace("<endedLine/>", "<endedLine>終了</endedLine>");
    let file = HopFile::parse(data.as_bytes()).unwrap();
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
        std::fs::read(dir.join("out.csv")).unwrap(),
        b"code\n00123\n\x8f\x49\x97\xb9"
    );
    // Substitution happens at run time for the trailer and the enclosure.
    let data = xml
        .replace("VALUE", "a'b")
        .replace("<endedLine/>", "<endedLine>${TAIL}</endedLine>")
        .replace(
            "<enclosure>\"</enclosure>",
            "<enclosure>${QUOTE}</enclosure>",
        )
        .replace(
            "<enclosure_forced>N</enclosure_forced>",
            "<enclosure_forced>Y</enclosure_forced>",
        );
    let file = HopFile::parse(data.as_bytes()).unwrap();
    let imported = import::convert(&file, &Project::find(&dir), &dir, &[]).unwrap();
    let definition = hoppin_engine::definition::parse(&imported.definition.to_toml()).unwrap();
    runner::run(
        &definition,
        &RunOptions {
            base_dir: dir.clone(),
            params: vec![("TAIL".into(), "done".into()), ("QUOTE".into(), "'".into())],
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(
        std::fs::read(dir.join("out.csv")).unwrap(),
        b"'code'\n'a''b'\ndone"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn hop_output_trims_only_the_file_and_preserves_java_whitespace_rules() {
    let dir = std::env::temp_dir().join(format!("hoppin-output-trim-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let xml = r#"<pipeline><info><name>trim</name></info><order>
      <hop><from>source</from><to>output</to><enabled>Y</enabled></hop></order>
      <transform><name>source</name><type>RowGenerator</type><limit>1</limit><fields>
        <field><name>code</name><type>String</type><nullif>  A  </nullif></field>
      </fields></transform><transform><name>output</name><type>TextFileOutput</type>
      <separator>,</separator><enclosure>"</enclosure><header>Y</header><format>UNIX</format>
      <file><name>out.csv</name><extention/></file><fields><field><name>code</name><type>String</type><trim_type>MODE</trim_type></field></fields></transform></pipeline>"#;
    for (mode, expected) in [("left", " A  "), ("right", "  A"), ("both", " A")] {
        let file = HopFile::parse(xml.replace("MODE", mode).as_bytes()).unwrap();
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
        let capture = std::sync::Arc::new(runner::Capture::new("output"));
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
            std::fs::read_to_string(dir.join("out.csv")).unwrap(),
            format!("code\n{expected}\n"),
            "{mode}"
        );
        assert_eq!(
            capture.rows.lock().unwrap()[0][0],
            hoppin_core::data::Value::Text("  A  ".into()),
            "{mode}"
        );
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn uniform_hop_null_marker_is_written_and_literal_collision_is_rejected() {
    let dir = std::env::temp_dir().join(format!("hoppin-output-null-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let xml = r#"<pipeline><info><name>marker</name></info><order><hop><from>source</from><to>output</to><enabled>Y</enabled></hop></order>
      <transform><name>source</name><type>RowGenerator</type><limit>1</limit><fields>
      <field><name>code</name><type>String</type><nullif>VALUE</nullif></field></fields></transform>
      <transform><name>output</name><type>TextFileOutput</type><separator>,</separator><enclosure>"</enclosure><header>Y</header><format>UNIX</format>
      <file><name>out.csv</name><extention/></file><fields><field><name>code</name><type>String</type><nullif>NULL</nullif></field></fields></transform></pipeline>"#;
    for (value, success) in [("", true), ("NULL", false)] {
        let file = HopFile::parse(xml.replace("VALUE", value).as_bytes()).unwrap();
        let imported = import::convert(&file, &Project::find(&dir), &dir, &[]).unwrap();
        let mut definition =
            hoppin_engine::definition::parse(&imported.definition.to_toml()).unwrap();
        definition.fail_on_rejected = true;
        std::fs::write(dir.join("out.csv"), "old\n").unwrap();
        let result = runner::run(
            &definition,
            &RunOptions {
                base_dir: dir.clone(),
                ..Default::default()
            },
        );
        assert_eq!(result.is_ok(), success, "{result:?}");
        assert_eq!(
            std::fs::read_to_string(dir.join("out.csv")).unwrap(),
            if success { "code\nNULL\n" } else { "old\n" }
        );
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn hop_output_preserves_distinct_null_markers_and_forced_quoting() {
    let dir = std::env::temp_dir().join(format!(
        "hoppin-output-distinct-null-{}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let xml = r#"<pipeline><info><name>markers</name></info><order><hop><from>source</from><to>output</to><enabled>Y</enabled></hop></order>
      <transform><name>source</name><type>RowGenerator</type><limit>1</limit><fields>
      <field><name>a</name><type>String</type><nullif/></field><field><name>b</name><type>String</type><nullif/></field></fields></transform>
      <transform><name>output</name><type>TextFileOutput</type><separator>,</separator><enclosure>"</enclosure><enclosure_forced>Y</enclosure_forced><header>Y</header><format>UNIX</format>
      <file><name>out.csv</name><extention/></file><fields>
      <field><name>a</name><type>String</type><nullif>NULL-A</nullif></field>
      <field><name>b</name><type>String</type><nullif> B </nullif></field></fields></transform></pipeline>"#;
    let file = HopFile::parse(xml.as_bytes()).unwrap();
    let imported = import::convert(&file, &Project::find(&dir), &dir, &[]).unwrap();
    let toml = imported.definition.to_toml();
    let definition = hoppin_engine::definition::parse(&toml).unwrap();
    runner::run(
        &definition,
        &RunOptions {
            base_dir: dir.clone(),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(
        std::fs::read(dir.join("out.csv")).unwrap(),
        b"\"a\",\"b\"\n\"NULL-A\",\" B \"\n"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn hop_output_missing_settings_use_hop_defaults() {
    let dir = std::env::temp_dir().join(format!("hoppin-output-defaults-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let xml = r#"<pipeline><info><name>defaults</name></info><order><hop><from>source</from><to>output</to><enabled>Y</enabled></hop></order>
      <transform><name>source</name><type>RowGenerator</type><limit>1</limit><fields>
      <field><name>a</name><type>String</type><nullif>A</nullif></field><field><name>b</name><type>String</type><nullif>B</nullif></field></fields></transform>
      <transform><name>output</name><type>TextFileOutput</type><file><name>out.csv</name><extention/></file></transform></pipeline>"#;
    let file = HopFile::parse(xml.as_bytes()).unwrap();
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
        std::fs::read(dir.join("out.csv")).unwrap(),
        if cfg!(windows) {
            b"AB\r\n".as_slice()
        } else {
            b"AB\n".as_slice()
        }
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn fixed_and_grouped_number_masks_write_hop_text() {
    let dir = std::env::temp_dir().join(format!("hoppin-output-masks-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("in.csv"), "a;b;c\n1234567.5;0.125;5\n;;\n").unwrap();
    let field = |name: &str, ty: &str, mask: &str| {
        format!(
            "<field><name>{name}</name><type>{ty}</type><format>{mask}</format><decimal>,</decimal><group>.</group></field>"
        )
    };
    let source = format!(
        r#"<pipeline><info><name>m</name></info>
<transform><name>input</name><type>CSVInput</type><filename>in.csv</filename><separator>;</separator><header>Y</header>
<fields><field><name>a</name><type>Number</type></field><field><name>b</name><type>Number</type></field><field><name>c</name><type>Integer</type></field></fields></transform>
<transform><name>output</name><type>TextFileOutput</type><separator>;</separator><header>Y</header><format>UNIX</format>
<file><name>out</name><extention>csv</extention></file><fields>{}{}{}</fields></transform>
<order><hop><from>input</from><to>output</to><enabled>Y</enabled></hop></order></pipeline>"#,
        field("a", "Number", "#,##0.00"),
        field("b", "Number", "0.0#"),
        field("c", "Integer", "00000"),
    );
    let file = HopFile::parse(source.as_bytes()).unwrap();
    let imported = import::convert(&file, &Project::find(&dir), &dir, &[]).unwrap();
    let def = hoppin_engine::definition::parse(&imported.definition.to_toml()).unwrap();
    runner::run(
        &def,
        &RunOptions {
            base_dir: dir.clone(),
            fail_on_rejected: true,
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(
        std::fs::read_to_string(dir.join("out.csv")).unwrap(),
        "a;b;c\n1.234.567,50;0,12;00005\n;;\n"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_number_is_written_with_its_decimal_symbol_without_a_format() {
    let xml = r#"<pipeline><info><name>decimal</name></info><order>
    <hop><from>source</from><to>output</to><enabled>Y</enabled></hop></order>
    <transform><name>source</name><type>DataGrid</type>
      <fields><field><name>n</name><type>Number</type></field></fields>
      <data><line><item>5</item></line><line><item>-0.005</item></line><line><item></item></line></data></transform>
    <transform><name>output</name><type>TextFileOutput</type><separator>;</separator>
      <enclosure>"</enclosure><header>N</header><format>UNIX</format><encoding>UTF-8</encoding>
      <file><name>out.csv</name><extention/></file>
      <fields><field><name>n</name><type>Number</type><length>-1</length><precision>2</precision>
        <decimal>,</decimal></field></fields></transform></pipeline>"#;
    let dir = std::env::temp_dir().join(format!("hoppin-output-decimal-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = HopFile::parse(xml.as_bytes()).unwrap();
    let imported = import::convert(&file, &Project::find(&dir), &dir, &[]).unwrap();
    let options = RunOptions {
        base_dir: dir.clone(),
        ..Default::default()
    };
    runner::run(&imported.definition, &options).unwrap();
    assert_eq!(
        std::fs::read_to_string(dir.join("out.csv")).unwrap(),
        "5,0\n-0,005\n\n"
    );
    std::fs::remove_dir_all(&dir).unwrap();
}
