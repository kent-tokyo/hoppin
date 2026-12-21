use crate::{HopFile, Project, import};
use hoppin_core::data::Value;
use hoppin_engine::runner::{self, Capture, RunOptions};
use std::sync::Arc;

fn xml(settings: &str, file_settings: &str, field_settings: &str, header: &str) -> String {
    format!(
        r#"<pipeline><info><name>input</name></info><order>
    <hop><from>read</from><to>output</to><enabled>Y</enabled></hop></order>
    <transform><name>read</name><type>TextFileInput2</type><separator>,</separator>
    <enclosure>"</enclosure><header>{header}</header>{settings}
    <file><name>input.csv</name>{file_settings}</file><fields>
    <field><name>code</name><type>String</type>{field_settings}</field>
    <field><name>number</name><type>String</type></field>
    <field><name>label</name><type>String</type></field>
    <field><name>space</name><type>String</type></field>
    </fields></transform>
    <transform><name>output</name><type>TextFileOutput</type><separator>,</separator><header>Y</header>
    <file><name>output.csv</name><extention/></file></transform></pipeline>"#
    )
}

#[test]
fn declared_text_fields_use_positions_and_preserve_string_values() {
    let dir = std::env::temp_dir().join(format!("hoppin-text-input-safety-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let input = dir.join("input.csv");
    for (header, contents) in [
        (
            "Y",
            "wrong,header,names,ignored\n00123,1234567890123456,NULL,  Tokyo  \n",
        ),
        ("N", "00123,1234567890123456,NULL,  Tokyo  \n"),
    ] {
        std::fs::write(&input, contents).unwrap();
        let source = xml(
            "<nr_headerlines>1</nr_headerlines>",
            "<file_required>Y</file_required>",
            "<trim_type>none</trim_type>",
            header,
        );
        let file = HopFile::parse(source.as_bytes()).unwrap();
        let converted = import::convert(&file, &Project::find(&dir), &dir, &[]).unwrap();
        let toml = converted.definition.to_toml();
        assert!(toml.contains("null-values = []"), "{toml}");
        let def = hoppin_engine::definition::parse(&toml).unwrap();
        let capture = Arc::new(Capture::new("output"));
        runner::run(
            &def,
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
            vec![vec![
                Value::Text("00123".into()),
                Value::Text("1234567890123456".into()),
                Value::Text("NULL".into()),
                Value::Text("  Tokyo  ".into())
            ]]
        );
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn unsupported_row_and_failure_settings_fail_with_actionable_diagnostics() {
    for (settings, file_settings, field_settings, expected) in [
        (
            "<accept_filenames>Y</accept_filenames>",
            "",
            "",
            "previous rows",
        ),
        (
            "<filters><filter><filter_string>skip</filter_string></filter></filters>",
            "",
            "",
            "filters",
        ),
        ("<line_wrapped>Y</line_wrapped>", "", "", "wrapped"),
        ("<layout_paged>Y</layout_paged>", "", "", "paged"),
        ("<noempty>N</noempty>", "", "", "blank lines"),
        ("<include>Y</include>", "", "", "filename"),
        ("<sizeFieldName>size</sizeFieldName>", "", "", "filename"),
        (
            "<error_ignored>Y</error_ignored>",
            "",
            "",
            "error suppression",
        ),
        (
            "<skip_bad_files>Y</skip_bad_files>",
            "",
            "",
            "error suppression",
        ),
        ("<limit>5</limit>", "", "", "row limit"),
        ("", "<file_required>N</file_required>", "", "optional"),
        (
            "",
            "<exclude_filemask>private.*</exclude_filemask>",
            "",
            "exclusion",
        ),
        ("", "<type>Fixed</type>", "", "non-CSV"),
        ("", "<compression>Zip</compression>", "", "compression"),
        ("", "", "<nullif>secret-marker</nullif>", "NULL markers"),
        ("", "", "<ifnull>fallback</ifnull>", "defaults"),
        ("", "", "<repeat>Y</repeat>", "repeat"),
        ("", "", "<format>0000</format>", "formatted string"),
    ] {
        let source = xml(settings, file_settings, field_settings, "Y");
        let file = HopFile::parse(source.as_bytes()).unwrap();
        let error = import::convert(
            &file,
            &Project::find(std::path::Path::new(".")),
            std::path::Path::new("."),
            &[],
        )
        .unwrap_err();
        assert!(error.contains(expected), "{expected}: {error}");
        assert!(!error.contains("secret-marker"));
    }
}

#[test]
fn missing_header_and_enclosure_use_hop_defaults_and_tab_is_preserved() {
    let dir = std::env::temp_dir().join(format!("hoppin-text-defaults-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("input.csv"),
        "00123\t1234567890123456\t\"NULL\"\t  Tokyo  \n",
    )
    .unwrap();
    let source = xml("", "<file_required>Y</file_required>", "", "N")
        .replacen("<separator>,</separator>", "<separator>\t</separator>", 1)
        .replacen("<enclosure>\"</enclosure>", "", 1)
        .replacen("<header>N</header>", "", 1);
    let file = HopFile::parse(source.as_bytes()).unwrap();
    let imported = import::convert(&file, &Project::find(&dir), &dir, &[]).unwrap();
    let def = hoppin_engine::definition::parse(&imported.definition.to_toml()).unwrap();
    let capture = Arc::new(Capture::new("output"));
    runner::run(
        &def,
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
        vec![vec![
            Value::Text("00123".into()),
            Value::Text("1234567890123456".into()),
            Value::Text("\"NULL\"".into()),
            Value::Text("  Tokyo  ".into())
        ]]
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn malformed_width_cannot_replace_existing_output_when_rejections_are_strict() {
    let dir = std::env::temp_dir().join(format!("hoppin-text-reject-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("input.csv"),
        "a,b,c,d\n00123,1234567890123456,NULL,valid\nshort,row\n",
    )
    .unwrap();
    std::fs::write(dir.join("output.csv"), "previous\n").unwrap();
    let file =
        HopFile::parse(xml("", "<file_required>Y</file_required>", "", "Y").as_bytes()).unwrap();
    let imported = import::convert(&file, &Project::find(&dir), &dir, &[]).unwrap();
    let def = hoppin_engine::definition::parse(&imported.definition.to_toml()).unwrap();
    let result = runner::run(
        &def,
        &RunOptions {
            base_dir: dir.clone(),
            fail_on_rejected: true,
            ..Default::default()
        },
    );
    assert!(result.is_err());
    assert_eq!(
        std::fs::read_to_string(dir.join("output.csv")).unwrap(),
        "previous\n"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn invalid_separator_and_unresolved_field_definitions_do_not_import() {
    let base = xml("", "<file_required>Y</file_required>", "", "Y");
    for (source, expected) in [
        (
            base.replace("<separator>,</separator>", "<separator/>")
                .replace("<separator>,</separator>", "<separator/>"),
            "explicit separator",
        ),
        (
            base.replacen(
                "<separator>,</separator>",
                "<separator>${SEP}</separator>",
                1,
            ),
            "fixed single",
        ),
        (
            base.replacen("<separator>,</separator>", "<separator>||</separator>", 1),
            "fixed single",
        ),
        (
            base.replacen("<separator>,</separator>", "<separator>\"</separator>", 1),
            "same character",
        ),
        (
            base.replacen(
                "<fields>",
                "<fields><field><name>bad</name><type>Integer</type></field>",
                1,
            ),
            "only String",
        ),
    ] {
        let file = HopFile::parse(source.as_bytes()).unwrap();
        let error = import::convert(
            &file,
            &Project::find(std::path::Path::new(".")),
            std::path::Path::new("."),
            &[],
        )
        .unwrap_err();
        assert!(error.contains(expected), "{error}");
    }
}
